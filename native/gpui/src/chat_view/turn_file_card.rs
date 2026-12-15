//! Glass presentation of already admitted turn records. Paths and diff lines
//! are plain labels; the only actions change this card's local disclosure.
use std::{cell::RefCell, rc::Rc};

use gpui::{App, Div, SharedString, Window, div, prelude::*, px, rgb};
use gpui_base::Button;
use pion_native_dev::turn_file_changes::{ChangedFile, FileChangeKind, TurnFileChanges};
use super::{ChatGlassFrame, FOREGROUND, MUTED, ink, status_disclosure::Disclosure};
use crate::{composer_view::MainView, controls::primary_activation};

const INITIAL_FILES: usize = 3;
const PREVIEW_LINES: usize = 24;
const LINE_HEIGHT: f32 = 18.;

/// Local disclosure fence; the records themselves belong to the history model.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Scope {
    pub(crate) epoch: u64,
    pub(crate) selection: u64,
    pub(crate) revision: String,
    pub(crate) leaf: String,
    pub(crate) window_start: u64,
    pub(crate) cwd: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Card {
    pub(crate) scope: Rc<Scope>,
    pub(crate) changes: TurnFileChanges,
}

#[derive(Default)]
pub(super) struct State {
    expanded: bool,
    selected: Option<usize>,
    preview: Disclosure,
    from_height: f32,
    lines: Vec<(SharedString, u32)>,
}

#[derive(Clone, Copy)]
enum Action { Files, Preview(usize) }

impl State {
    fn height(&self, immediate: bool) -> f32 {
        let target = if self.preview.open { self.lines.len() as f32 * LINE_HEIGHT } else { 0. };
        if immediate || !self.preview.moving() { return target; }
        let progress = if self.preview.open { self.preview.amount } else { 1. - self.preview.amount };
        self.from_height + (target - self.from_height) * progress
    }

    fn activate(&mut self, action: Action, changes: &TurnFileChanges, immediate: bool) {
        match action {
            Action::Files => {
                self.expanded = !self.expanded;
                if !self.expanded && self.selected.is_some_and(|i| i >= INITIAL_FILES) {
                    *self = Self::default();
                }
            }
            Action::Preview(index) => {
                // Rebase the shared fold curve on displayed pixels, including a mid-flight switch.
                self.from_height = self.height(false);
                let open = self.selected != Some(index) || !self.preview.open;
                if self.selected != Some(index) {
                    self.lines = preview_lines(&changes.files[index]);
                    self.selected = Some(index);
                }
                self.preview = Disclosure::new(!open);
                let target = if open { self.lines.len() as f32 * LINE_HEIGHT } else { 0. };
                self.preview.set_open(open, immediate || self.from_height == target);
            }
        }
    }

    pub(super) fn advance(&mut self, dt: f64, immediate: bool) -> (bool, bool) {
        let changed = self.preview.advance(dt, immediate);
        (changed, self.preview.moving())
    }
}

#[derive(Clone)]
pub(super) struct Controls {
    pub(super) card: Rc<Card>,
    pub(super) owner: gpui::WeakEntity<MainView>,
    pub(super) current: Rc<dyn Fn() -> bool>,
    pub(super) enabled: bool,
    pub(super) immediate: bool,
    pub(super) forced: bool,
}

impl Controls {
    fn button(&self, id: SharedString, label: impl Into<SharedString>, selected: bool,
        state: &Rc<RefCell<State>>, action: Action) -> Button {
        let this = self.clone();
        let state = state.clone();
        let label: SharedString = label.into();
        Button::new(id).accessibility_label(label).disabled(!self.enabled).tab_stop(self.enabled)
            .px_2().min_h(px(24.)).text_size(px(12.)).border_0().rounded(px(5.))
            .when(self.forced, |b| b.border_1().border_color(rgb(0xffffff)))
            .when(selected, |b| b.bg(if self.forced { rgb(0x383838) } else { gpui::rgba(0xe8f4f529) }))
            .focus_visible(|style| style.underline())
            .on_click(move |event, window: &mut Window, cx: &mut App| {
                if !this.enabled || !primary_activation(event) || !(this.current)()
                    || !window.is_visible() || !window.is_window_active() { return; }
                let _ = this.owner.update(cx, |view, cx| {
                    if !view.workspace_focus_available() || view.backend_draft_has_preedit(window, cx) { return; }
                    cx.stop_propagation();
                    state.borrow_mut().activate(action, &this.card.changes, this.immediate);
                    cx.notify();
                });
            })
    }
}

pub(super) fn render(state: &Rc<RefCell<State>>, frame: &ChatGlassFrame, controls: Controls) -> Div {
    let card = &controls.card;
    let model = &card.changes;
    let scope = &card.scope;
    let key = format!("{}-{}-{}-{}", scope.epoch, scope.selection, scope.window_start, model.user_key);
    let forced = controls.forced;
    let view = state.borrow();
    let (adds, dels) = model.files.iter().fold((Some(0usize), Some(0usize)), |(a, d), file|
        (a.zip(file.additions).and_then(|(a, b)| a.checked_add(b)),
         d.zip(file.deletions).and_then(|(a, b)| a.checked_add(b))));
    let open = view.preview.open;
    let review = if open { "收起记录" } else { "查看记录" };
    let id = |suffix| SharedString::from(format!("turn-files-{key}-{suffix}"));
    let mut card = div().relative().w_full().min_w_0().max_w(px(600.)).rounded(px(12.))
        .flex().flex_col().gap_1().px_2().py_2().text_size(px(13.)).text_color(ink(forced, FOREGROUND))
        .when(forced, |d| d.bg(rgb(0x000000)).border_1().border_color(rgb(0xffffff)))
        .when(!forced, |d| d.child(frame.surface(card_corner)))
        .child(div().flex().flex_wrap().items_center().gap_2()
            .child(format!("本轮记录 {} 个文件", model.files.len())).child(stats(adds, dels, forced))
            .child(controls.button(id("review"), review, open, state, Action::Preview(if open { view.selected.unwrap_or(0) } else { 0 }))
                .child(review)))
        .child(div().text_color(ink(forced, MUTED)).child("本轮成功的 edit/write 工具记录，非 Git 净变化。"));
    let limit = if view.expanded { model.files.len() } else { INITIAL_FILES };
    for (index, file) in model.files.iter().take(limit).enumerate() {
        let selected = view.selected == Some(index);
        let path = display_path(&file.path, &scope.cwd);
        let label = format!("{}：{}，+{}，−{}", if selected && open { "收起记录" } else { "查看记录" },
            path, stat(file.additions), stat(file.deletions));
        card = card.child(controls.button(format!("turn-files-{key}-file-{index}").into(), label,
            selected && open, state, Action::Preview(index)).w_full().min_w_0().justify_between().gap_2()
            .child(div().flex_1().min_w_0().truncate().child(path))
            .child(stats(file.additions, file.deletions, forced)));
        if selected {
            let height = view.height(controls.immediate);
            if height > 0. { card = card.child(preview(&view.lines, height, forced)); }
        }
    }
    if model.files.len() > INITIAL_FILES {
        let label = if view.expanded { "收起文件 ▴".to_owned() }
            else { format!("再显示 {} 个文件 ▾", model.files.len() - INITIAL_FILES) };
        card = card.child(controls.button(id("more"), label.clone(), view.expanded, state, Action::Files).child(label));
    }
    div().w_full().mt_2().child(card)
}

fn card_corner(width: f32, height: f32) -> f32 { 12_f32.min(width.min(height) * 0.5) }

fn display_path(path: &str, cwd: &str) -> String {
    let root = cwd.trim_end_matches(['/', '\\']);
    let relative = path.strip_prefix(root)
        .and_then(|rest| rest.strip_prefix(['/', '\\']))
        .filter(|rest| !rest.is_empty())
        .unwrap_or(path);
    relative.chars().map(|c| if c.is_control() { '�' } else { c }).collect()
}

fn stat(value: Option<usize>) -> String { value.map_or_else(|| "?".into(), |n| n.to_string()) }

fn stats(additions: Option<usize>, deletions: Option<usize>, forced: bool) -> Div {
    div().flex().flex_none().gap_2()
        .child(div().text_color(ink(forced, 0x86e3ab)).child(format!("+{}", stat(additions))))
        .child(div().text_color(ink(forced, 0xffaaa5)).child(format!("−{}", stat(deletions))))
}

fn preview_lines(file: &ChangedFile) -> Vec<(SharedString, u32)> {
    let mut omitted = file.operations.iter().any(|op| op.partial);
    let mut lines = file.operations.iter().flat_map(|op| {
        op.preview.as_deref().into_iter().flat_map(move |text| {
            let write = op.kind == FileChangeKind::Write;
            // A captured write can include trailing blank lines; its recorded
            // counts distinguish those lines from a known empty write.
            let len = if write { op.additions.saturating_sub(op.omitted_lines) } else { usize::MAX };
            text.split('\n').take(len).enumerate().map(move |(i, text)| (write, i, text))
        })
    }).peekable();
    let mut rows = Vec::new();
    for (write, i, text) in lines.by_ref().take(PREVIEW_LINES) {
        let color = if write || text.starts_with('+') { 0x86e3ab }
            else if text.starts_with('-') { 0xffaaa5 } else { FOREGROUND };
        let end = text.char_indices().nth(400).map_or(text.len(), |(i, _)| i);
        let mut displayed = if write { format!("+{} ", i + 1) } else { String::new() };
        // Keep terminal/control characters out of the layout. No parsing as Markdown.
        displayed.extend(text[..end].chars().map(|c| if c == '\t' { ' ' } else if c.is_control() { '�' } else { c }));
        if end < text.len() { displayed.push('…'); omitted = true; }
        rows.push((displayed.into(), color));
    }
    if omitted || lines.peek().is_some() {
        rows.push(("仅显示部分记录".into(), MUTED));
    }
    if rows.is_empty() {
        rows.push(("该工具记录没有可显示的文本差异".into(), MUTED));
    }
    rows
}

fn preview(lines: &[(SharedString, u32)], height: f32, forced: bool) -> crate::p4_models::panel_style::CodeText {
    let body = div().w_full().h(px(height)).flex_none().flex().flex_col().overflow_hidden().px_2()
        .line_height(px(LINE_HEIGHT)).children(lines.iter().map(|(text, color)|
            div().min_w_0().h(px(LINE_HEIGHT)).flex_none().truncate()
                .text_color(ink(forced, *color)).child(text.clone())));
    crate::p4_models::panel_style::CodeText(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pion_native_dev::turn_file_changes::CapturedFileChange;

    #[test]
    fn switches_and_reversals_use_visible_height_including_the_omission_row() {
        let file = |n| ChangedFile { path: format!("{n}"), additions: None, deletions: None,
            operations: vec![CapturedFileChange { kind: FileChangeKind::Write, call_id: format!("{n}"),
                additions: n, deletions: 0, partial: false, omitted_lines: 0, preview: Some("x\n".repeat(n).into()) }] };
        let changes = TurnFileChanges { user_key: 1, tail_key: 2, files: vec![file(30), file(4), file(4)] };
        let mut view = State::default();
        let select = |view: &mut State, index| view.activate(Action::Preview(index), &changes, false);
        select(&mut view, 0);
        assert_eq!(view.height(false), 0.);
        view.advance(0.2, false);
        let tall = (PREVIEW_LINES + 1) as f32 * LINE_HEIGHT;
        let short = 4. * LINE_HEIGHT;
        assert_eq!(view.height(false), tall);
        select(&mut view, 1);
        assert_eq!(view.height(false), tall);
        view.advance(0.05, false);
        let mid = view.height(false);
        assert!(short < mid && mid < tall);
        select(&mut view, 0);
        assert_eq!(view.height(false), mid);
        view.advance(0.04, false);
        assert!(view.height(false) > mid);
        view.activate(Action::Preview(1), &changes, true);
        select(&mut view, 2);
        assert_eq!(view.height(false), short);
        assert!(!view.preview.moving());
        select(&mut view, 2);
        view.advance(0.04, false);
        let closing = view.height(false);
        assert!(0. < closing && closing < short);
        select(&mut view, 0);
        assert_eq!(view.height(false), closing);
        view.advance(0., true);
        assert_eq!(view.height(false), tall);
    }
}
