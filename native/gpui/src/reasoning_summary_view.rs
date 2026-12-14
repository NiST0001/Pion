//! Local disclosure for an already-admitted, user-visible reasoning summary.
use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui::{App, ClickEvent, Div, Pixels, Point, SharedString, Window, div, prelude::*, px, rgb};
use gpui_base::Button;
use super::{BackendRow, FOREGROUND, MUTED, ink, status_disclosure::Disclosure};
use crate::{composer_view::MainView, controls::primary_activation};
use pion_native_dev::chat_state::ThinkingSummary;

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
    provider: String,
    lines: Vec<Option<SharedString>>,
    partial: bool,
}

impl Summary {
    pub(super) fn scope(&self) -> &Scope { &self.scope }

    pub(crate) fn new(scope: Rc<Scope>, summary: &ThinkingSummary) -> Option<Self> {
        let partial = summary.partial;
        let text = summary.text.as_str();
        if text.is_empty() && !partial { return None; }
        let lines = text.lines().map(|line| {
            (!line.is_empty()).then(|| SharedString::from(line.to_owned()))
        }).collect();
        use pion_native_dev::chat_state::ThinkingSummarySource;
        let provider = match &summary.source {
            ThinkingSummarySource::OpenAiResponses => "OpenAI".to_owned(),
            ThinkingSummarySource::CodexResponses => "OpenAI Codex".to_owned(),
            ThinkingSummarySource::Provider(provider) => provider.clone(),
        };
        Some(Self { scope, provider, lines, partial })
    }
}

#[cfg(test)]
mod summary_tests {
    use super::*;
    use pion_native_dev::chat_state::ThinkingSummarySource;

    #[test]
    fn expanded_thinking_shares_the_drawer_foreground() {
        let scope = Rc::new(Scope { epoch: 1, selection: 2, source: None, leaf: None });
        let summary = Summary::new(scope.clone(), &ThinkingSummary {
            source: ThinkingSummarySource::CodexResponses, text: "Summary".into(), partial: false,
        }).unwrap();
        for forced in [false, true] {
            let controls = Controls { owner: gpui::WeakEntity::new_invalid(), states: States::default(),
                generation: 1, enabled: true, immediate: true, forced };
            let fold = LocalFold::default();
            fold.borrow_mut().pose.set_open(true, true);
            controls.states.borrow_mut().insert(1, (scope.clone(), fold));
            let mut row = render(1, &summary, controls);
            assert_eq!(row.text_style().color, Some(ink(forced, FOREGROUND).into()));
        }
    }

    #[test]
    fn admitted_summary_keeps_long_text_and_original_provider() {
        let scope = Rc::new(Scope { epoch: 1, selection: 2, source: None, leaf: None });
        let text = format!("\t{}\u{0085}\u{2028}\u{0001}", "long line\n".repeat(2000));
        let summary = ThinkingSummary { source: ThinkingSummarySource::Provider("custom-provider".into()),
            text: text.clone(), partial: false };
        let view = Summary::new(scope, &summary).unwrap();
        assert_eq!(view.provider, "custom-provider");
        assert!(!view.partial);
        assert!(view.lines.len() > 64);
        assert_eq!(view.lines[0].as_ref().unwrap().as_ref(), "\tlong line");
        assert_eq!(view.lines.last().unwrap().as_ref().unwrap().as_ref(), "\u{0085}\u{2028}\u{0001}");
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

const HEADER_HEIGHT: f32 = 34.;

impl Controls {
    pub(super) fn is_open(&self, key: u64) -> bool {
        self.states.borrow().get(&key).is_some_and(|(_, fold)| {
            let pose = &fold.borrow().pose;
            pose.open || !self.immediate && pose.amount > 0.
        })
    }

    // Consecutive closed headers share a pitch. Open text and tool groups
    // split the run and retain their natural height and interaction state.
    pub(super) fn flush(&self, body: Div, rows: &Rc<[BackendRow]>, pending: &mut Vec<(usize, u64)>, gap: f32) -> Div {
        if pending.is_empty() { return body; }
        let headers = std::mem::take(pending);
        let controls = self.clone();
        let rows = rows.clone();
        body.child(crate::controls::RowBand::new(headers.len(), HEADER_HEIGHT, gap, move |visible, _, _, _| {
            headers[visible].iter().map(|&(index, key)| {
                let summary = rows[index].reasoning_summary.as_ref().unwrap();
                render(key, summary, controls.clone()).into_any_element()
            }).collect()
        }))
    }
}

pub(super) fn render(key: u64, summary: &Summary, controls: Controls) -> Div {
    let fold = controls.states.borrow_mut().entry(key)
        .or_insert_with(|| (summary.scope.clone(), Rc::default())).1.clone();
    let open = fold.borrow().pose.open;
    let amount = if controls.immediate { if open { 1. } else { 0. } } else { fold.borrow().pose.amount };
    let pressed = fold.clone();
    let owner = controls.owner.clone();
    let generation = controls.generation;
    let forced = controls.forced;
    let provider = summary.provider.clone();
    let clipped = if summary.partial { "，已截断" } else { "" };
    let action = if open { "收起" } else { "展开" };
    let button = Button::new(SharedString::from(format!("reasoning-summary-{key}")))
        .accessibility_label(format!("{action} {provider} 提供的思考{clipped}"))
        .aria_expanded(open).text_size(px(18.)).line_height(px(26.)).disabled(!controls.enabled).tab_stop(controls.enabled)
        .min_w_0().h_auto().min_h(px(HEADER_HEIGHT)).px_2().gap_2().justify_start().border_0().rounded(px(5.))
        .when(!open, |button| button.h(px(HEADER_HEIGHT)).whitespace_nowrap().overflow_hidden())
        .when(forced, |button| button.border_1().border_color(rgb(0xffffff)))
        .focus_visible(|style| style.underline())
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
                fold.pose.set_open(open, immediate);
                fold.waiting_layout = open && !immediate;
                cx.stop_propagation();
                cx.notify();
                window.refresh();
            });
        })
        .child(if open { "▾" } else { "▸" }).child("思考");

    div().min_w_0().flex().flex_col().items_start().gap(px(5.)).text_size(px(17.)).line_height(px(25.))
        .text_color(ink(forced, FOREGROUND)).child(button)
        .when(open || amount > 0., |body| body.child(super::status_disclosure::detail(("summary-reveal", key), amount,
            div().w_full().min_w_0().pl(px(26.)).flex().flex_col()
            .children(summary.lines.iter().map(|line| match line {
                Some(text) => div().w_full().min_w_0().whitespace_normal().child(text.clone()),
                None => div().h(px(8.)),
            }))
            .when(summary.partial, |body| body.child(div().mt_1().text_color(ink(forced, MUTED))
                .child("思考内容已截断，仅显示开头。"))))))
}
