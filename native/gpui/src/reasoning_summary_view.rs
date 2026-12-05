//! Local disclosure for an already-admitted, user-visible reasoning summary.
use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui::{App, ClickEvent, Div, Pixels, Point, SharedString, Window, div, prelude::*, px, rgb};
use gpui_base::Button;
use super::{BackendRow, FOREGROUND, MUTED, ink, status_disclosure::Disclosure};
use crate::{composer_view::MainView, controls::primary_activation};
use pion_native_dev::chat_state::ThinkingSummary;

const MAX_BYTES: usize = 8 * 1024;
const MAX_LINES: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Scope {
    pub epoch: u64,
    pub selection: u64,
    pub source: Option<String>,
    pub leaf: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Summary {
    scope: Rc<Scope>,
    provider: &'static str,
    lines: Vec<Option<SharedString>>,
    partial: bool,
}

impl Summary {
    pub(super) fn scope(&self) -> &Scope { &self.scope }

    pub(crate) fn new(scope: Rc<Scope>, summary: &ThinkingSummary) -> Option<Self> {
        let mut display = String::new();
        let mut lines = 1;
        let mut clipped = false;
        for (start, c) in summary.text.char_indices() {
            if start + c.len_utf8() > MAX_BYTES {
                clipped = true;
                break;
            }
            let c = match c {
                '\r' => continue,
                '\t' => ' ',
                '\u{0085}' | '\u{2028}' | '\u{2029}' => '\n',
                c if c.is_control() => continue,
                c => c,
            };
            if c == '\n' { lines += 1; }
            if lines > MAX_LINES {
                clipped = true;
                break;
            }
            display.push(c);
        }
        let partial = summary.partial || clipped;
        let text = display.trim();
        if text.is_empty() && !partial { return None; }
        let lines = text.lines().map(|line| {
            let line = line.trim();
            (!line.is_empty()).then(|| SharedString::from(line.to_owned()))
        }).collect();
        Some(Self { scope, provider: summary.source.label(), lines, partial })
    }
}

#[derive(Default)]
pub(super) struct Fold {
    pose: Disclosure,
    waiting_layout: bool,
    pressed: Option<(u64, Point<Pixels>)>,
}

impl Fold {
    pub(super) fn suspend(&mut self) {
        self.pressed = None;
        self.advance(0., true);
    }

    pub(super) fn layout_applied(&mut self) { self.waiting_layout = false; }

    pub(super) fn advance(&mut self, dt: f64, immediate: bool) -> (bool, bool) {
        if self.waiting_layout && !immediate { return (false, true); }
        self.waiting_layout = false;
        let changed = self.pose.advance(dt, immediate);
        (changed, self.pose.moving())
    }
}

type LocalFold = Rc<RefCell<Fold>>;
pub(super) type States = Rc<RefCell<HashMap<u64, (Rc<Scope>, LocalFold)>>>;

pub(super) fn reconcile(rows: &[BackendRow], states: &States) {
    let mut admitted = HashMap::new();
    for row in rows {
        let Some(key) = row.render_key else { continue; };
        admitted.entry(key).and_modify(|slot| *slot = None)
            .or_insert(row.reasoning_summary.as_ref().map(|summary| &summary.scope));
    }
    states.borrow_mut().retain(|key, (scope, _)| {
        let Some(next) = admitted.get(key).copied().flatten() else { return false; };
        let compatible = scope.epoch == next.epoch && scope.selection == next.selection
            && (scope.source.is_none() || (scope.source == next.source && scope.leaf == next.leaf));
        if compatible { *scope = next.clone(); }
        compatible
    });
}

#[derive(Clone)]
pub(super) struct Controls {
    pub owner: gpui::WeakEntity<MainView>,
    pub states: States,
    pub generation: u64,
    pub enabled: bool,
    pub immediate: bool,
    pub forced: bool,
}

pub(super) fn render(key: u64, summary: &Summary, controls: Controls) -> Div {
    let fold = controls.states.borrow_mut().entry(key)
        .or_insert_with(|| (summary.scope.clone(), Rc::default())).1.clone();
    let open = fold.borrow().pose.open;
    let amount = if controls.immediate { 1. } else { fold.borrow().pose.amount };
    let pressed = fold.clone();
    let owner = controls.owner.clone();
    let generation = controls.generation;
    let forced = controls.forced;
    let provider = summary.provider;
    let clipped = if summary.partial { "，已截断" } else { "" };
    let action = if open { "收起" } else { "展开" };
    let button = Button::new(SharedString::from(format!("reasoning-summary-{key}")))
        .accessibility_label(format!("{action} {provider} 提供的公开摘要{clipped}"))
        .aria_expanded(open).disabled(!controls.enabled).tab_stop(controls.enabled)
        .min_w_0().h_auto().min_h(px(28.)).px_2().gap_2().justify_start().border_0().rounded(px(5.))
        .when(forced, |button| button.border_1().border_color(rgb(0xffffff)))
        .text_color(ink(forced, FOREGROUND)).focus_visible(|style| style.underline())
        .when(controls.enabled, |button| button.cursor_pointer().capture_any_mouse_down(move |event, window, cx| {
            // Leave mouse focus with the editor, particularly during IME composition.
            window.prevent_default();
            let armed = event.button == gpui::MouseButton::Left && window.is_window_active() && window.is_visible()
                && !cx.has_active_drag() && gpui_base::active_focus_trap(window, cx).is_none()
                && owner.update(cx, |view, cx| view.activity_drawer_current(generation, window, cx)).unwrap_or(false);
            // Admission survives visual refreshes only within the same drawer.
            pressed.borrow_mut().pressed = armed.then_some((generation, event.position));
            if !armed { cx.stop_propagation(); }
        }))
        .on_click(move |event, window: &mut Window, cx: &mut App| {
            let press = fold.borrow_mut().pressed.take();
            if let ClickEvent::Mouse(click) = event
                && press != Some((controls.generation, click.down.position)) { return; }
            if !controls.enabled || !primary_activation(event) || !window.is_visible() || !window.is_window_active()
                || cx.has_active_drag() || gpui_base::active_focus_trap(window, cx).is_some() { return; }
            let _ = controls.owner.update(cx, |view, cx| {
                if !view.activity_drawer_current(controls.generation, window, cx)
                    || !controls.states.borrow().get(&key).is_some_and(|(_, active)| Rc::ptr_eq(active, &fold)) { return; }
                let immediate = controls.immediate || cx.reduce_motion();
                let mut fold = fold.borrow_mut();
                let open = !fold.pose.open;
                fold.pose.set_open(open, immediate || !open);
                fold.waiting_layout = open && !immediate;
                cx.stop_propagation();
                cx.notify();
                window.refresh();
            });
        })
        .child(if open { "▾" } else { "▸" }).child("公开思考摘要").child(provider);

    div().min_w_0().flex().flex_col().items_start().gap(px(5.)).text_size(px(13.)).line_height(px(19.))
        .child(button)
        .when(open, |body| body.child(div().w_full().min_w_0().flex().flex_col().opacity(amount)
            .children(summary.lines.iter().map(|line| match line {
                Some(text) => div().w_full().min_w_0().whitespace_normal().child(text.clone()),
                None => div().h(px(8.)),
            }))
            .when(summary.partial, |body| body.child(div().mt_1().text_color(ink(forced, MUTED))
                .child("摘要已达显示上限，仅显示开头。")))))
}
