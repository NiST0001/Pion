//! Compact, display-only user history rail. The parent owns selection, reads and
//! positioning; this entity emits only actual IDs from the accepted full index.
use std::{collections::BTreeMap, ops::Range};
use gpui::{div, prelude::*, px, rgb, Context, EventEmitter, FocusHandle, Window};
use gpui_base::Button;
use crate::{history_index::HistoryIndex, theme::{self, NativePalette}};

const VISIBLE_LIMIT: usize = 9;
const SUMMARY_LIMIT: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryNavigationEvent {
    Jump { entry_id: String },
}

/// Keep the entire source, allocating controls only for nearby actual users.
fn visible_window(total: usize, active: Option<usize>) -> Range<usize> {
    let start = active.filter(|slot| *slot < total).unwrap_or(0)
        .saturating_sub(VISIBLE_LIMIT / 2).min(total.saturating_sub(VISIBLE_LIMIT));
    start..start.saturating_add(VISIBLE_LIMIT).min(total)
}

fn same_source(current: Option<&HistoryIndex>, next: Option<&HistoryIndex>) -> bool {
    match (current, next) {
        (None, None) => true,
        (Some(a), Some(b)) => a.source_revision == b.source_revision
            && a.leaf_id == b.leaf_id && a.total == b.total,
        _ => false,
    }
}

#[derive(Clone, Copy)]
enum Destination { Previous, Next, First, Last }

/// Unknown position has no inferred neighbour: arrows explicitly select the
/// first/last real user. A known position moves exactly one actual user at a time.
fn destination(total: usize, active: Option<usize>, direction: Destination) -> Option<usize> {
    if total == 0 { return None; }
    let active = active.filter(|slot| *slot < total);
    match direction {
        Destination::First => Some(0),
        Destination::Last => Some(total - 1),
        Destination::Previous => match active {
            Some(slot) => slot.checked_sub(1),
            None => Some(0),
        },
        Destination::Next => match active {
            Some(slot) => slot.checked_add(1).filter(|next| *next < total),
            None => Some(total - 1),
        },
    }
}

// Plain single-line display only; never parse Markdown or use the snippet as ID.
fn summary(text: &str) -> String {
    let mut output = String::new();
    let mut length = 0;
    let mut space = false;
    for ch in text.chars() {
        if ch.is_whitespace() || ch.is_control() {
            space = !output.is_empty();
            continue;
        }
        let needed = 1 + usize::from(space);
        if length + needed > SUMMARY_LIMIT {
            output.push('…');
            break;
        }
        if space { output.push(' '); length += 1; space = false; }
        output.push(ch);
        length += 1;
    }
    if output.is_empty() { "空用户正文".to_owned() } else { output }
}

pub struct HistoryNavigator {
    index: Option<HistoryIndex>,
    // Rebuilt only with a different frozen source; active-only updates avoid a
    // full index clone/scan, and never touch the parent's message scroll handle.
    slots: BTreeMap<String, usize>,
    active: Option<usize>,
    enabled: bool,
    palette: NativePalette,
    focus: FocusHandle,
}
impl EventEmitter<HistoryNavigationEvent> for HistoryNavigator {}

impl HistoryNavigator {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self { index: None, slots: BTreeMap::new(), active: None, enabled: false,
            palette: NativePalette::default(), focus: cx.focus_handle() }
    }

    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        if self.palette == palette { return; }
        self.palette = palette;
        cx.notify();
    }

    pub fn update_index(&mut self, index: Option<&HistoryIndex>, active_entry: Option<&str>,
        enabled: bool, cx: &mut Context<Self>) {
        let changed_source = !same_source(self.index.as_ref(), index);
        if changed_source {
            self.index = index.cloned();
            self.slots = self.index.as_ref().map(|index| index.landmarks.iter().enumerate()
                .map(|(slot, landmark)| (landmark.entry_id.clone(), slot)).collect())
                .unwrap_or_default();
        }
        let active = active_entry.and_then(|id| self.slots.get(id).copied());
        if changed_source || self.active != active || self.enabled != enabled {
            self.active = active;
            self.enabled = enabled;
            cx.notify();
        }
    }

    fn jump(&mut self, slot: usize, cx: &mut Context<Self>) {
        if !self.enabled { return; }
        let Some(landmark) = self.index.as_ref().and_then(|index| index.landmarks.get(slot)) else { return; };
        // Activity remains authoritative in the parent. Emitting a request never
        // claims the corresponding row was loaded or successfully positioned.
        cx.emit(HistoryNavigationEvent::Jump { entry_id: landmark.entry_id.clone() });
    }

    fn navigate(&mut self, direction: Destination, cx: &mut Context<Self>) {
        let total = self.index.as_ref().map_or(0, |index| index.landmarks.len());
        if let Some(slot) = destination(total, self.active, direction) { self.jump(slot, cx); }
    }
}

impl Render for HistoryNavigator {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let c = palette.colors();
        let count = self.index.as_ref().map_or(0, |index| index.landmarks.len());
        let previous = destination(count, self.active, Destination::Previous);
        let next = destination(count, self.active, Destination::Next);
        let previous_label = if self.active.is_some() { "上一个用户消息" } else { "选择首个用户消息" };
        let next_label = if self.active.is_some() { "下一个用户消息" } else { "选择末个用户消息" };
        let rail = div().id("history-navigation").track_focus(&self.focus)
            .w_full().min_w_0().h(px(32.)).min_h(px(32.)).max_h(px(32.))
            .flex_shrink_0().flex().items_center().gap_1().px_2().overflow_hidden()
            .border_b_1().border_color(rgb(c.border)).text_color(rgb(c.muted))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if !this.enabled || event.keystroke.modifiers.control
                    || event.keystroke.modifiers.alt || event.keystroke.modifiers.platform { return; }
                let direction = match event.keystroke.key.as_str() {
                    "left" | "up" => Destination::Previous,
                    "right" | "down" => Destination::Next,
                    "home" => Destination::First,
                    "end" => Destination::Last,
                    _ => return,
                };
                this.navigate(direction, cx);
                cx.stop_propagation();
            }))
            .child(theme::button("history-navigation-previous", "‹", palette)
                .accessibility_label(previous_label).h(px(26.)).w(px(26.)).px_0().flex_shrink_0()
                .disabled(!self.enabled || previous.is_none())
                .on_click(cx.listener(|this, _, _, cx| this.navigate(Destination::Previous, cx))));
        let mut markers = div().min_w_0().flex().items_center().gap_1().overflow_hidden();
        if let Some(index) = self.index.as_ref() {
            for slot in visible_window(count, self.active) {
                let landmark = &index.landmarks[slot];
                let selected = self.active == Some(slot);
                let label = landmark.ordinal.to_string();
                let accessible = format!("用户消息 {} · {}", landmark.ordinal, summary(&landmark.snippet));
                markers = markers.child(Button::new(("history-navigation-user", landmark.ordinal))
                    .accessibility_label(accessible).h(px(26.)).min_w(px(22.)).px_1()
                    .flex_shrink_0().rounded(px(6.)).border_b_1()
                    .border_color(rgb(if selected { c.accent } else { c.border }))
                    .bg(rgb(if selected { c.raised } else { c.panel }))
                    .text_color(rgb(if selected { c.accent } else { c.muted })).text_size(px(11.))
                    .cursor_pointer().hover(move |style| style.bg(rgb(c.surface)))
                    .focus_visible(move |style| style.border_color(rgb(c.accent)))
                    .styles(|styles| styles.disabled(|style| style.opacity(if palette == NativePalette::Contrast { 1. } else { 0.45 })))
                    .disabled(!self.enabled).child(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.jump(slot, cx))));
            }
        }
        let hint = match self.index.as_ref() {
            None => "用户索引尚未加载".to_owned(),
            Some(_) if count == 0 => "所选分支暂无用户消息".to_owned(),
            Some(index) => match self.active.and_then(|slot| index.landmarks.get(slot)) {
                Some(landmark) => format!("{} / {} · {}", landmark.ordinal, count, summary(&landmark.snippet)),
                None => "当前位置未知 · ‹ 首条 / › 末条".to_owned(),
            },
        };
        rail.child(markers).child(theme::button("history-navigation-next", "›", palette)
                .accessibility_label(next_label).h(px(26.)).w(px(26.)).px_0().flex_shrink_0()
                .disabled(!self.enabled || next.is_none())
                .on_click(cx.listener(|this, _, _, cx| this.navigate(Destination::Next, cx))))
            .child(div().min_w_0().flex_1().truncate().whitespace_nowrap().text_size(px(11.)).child(hint))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history_index::Landmark;

    #[test]
    fn bounded_windows_reach_every_actual_user_without_groups() {
        for total in [0, 1, 8, 9, 10, 1001] {
            for slot in 0..total {
                let window = visible_window(total, Some(slot));
                assert!(window.contains(&slot));
                assert!(window.len() <= VISIBLE_LIMIT);
                assert!(window.end <= total);
                assert_eq!(destination(total, Some(slot), Destination::Previous), slot.checked_sub(1));
                assert_eq!(destination(total, Some(slot), Destination::Next), (slot + 1 < total).then_some(slot + 1));
            }
            assert!(visible_window(total, None).len() <= VISIBLE_LIMIT);
        }
    }

    #[test]
    fn unknown_has_explicit_endpoints_and_never_guesses_an_active_id() {
        assert_eq!(destination(0, None, Destination::First), None);
        assert_eq!(destination(15, None, Destination::Previous), Some(0));
        assert_eq!(destination(15, None, Destination::Next), Some(14));
        let index = HistoryIndex { source_revision: "source".into(), total: 7,
            leaf_id: Some("leaf".into()), landmarks: vec![Landmark {
                entry_id: "real-user".into(), entry_index: 3, ordinal: 1,
                snippet: "same text".into(), message_timestamp: None,
            }] };
        let slots: BTreeMap<_, _> = index.landmarks.iter().enumerate()
            .map(|(slot, item)| (item.entry_id.as_str(), slot)).collect();
        assert_eq!(slots.get("real-user"), Some(&0));
        assert_eq!(slots.get("same text"), None);
        assert_eq!(slots.get("missing-user"), None);
        let mut changed = index.clone();
        assert!(same_source(Some(&index), Some(&changed)));
        changed.total += 1;
        assert!(!same_source(Some(&index), Some(&changed)));
        changed = index.clone(); changed.leaf_id = Some("other".into());
        assert!(!same_source(Some(&index), Some(&changed)));
        changed = index.clone(); changed.source_revision = "other".into();
        assert!(!same_source(Some(&index), Some(&changed)));
    }

    #[test]
    fn summary_is_bounded_plain_single_line_unicode() {
        assert_eq!(summary(" \n\t"), "空用户正文");
        assert_eq!(summary("一\n\t二\0三"), "一 二 三");
        let value = summary(&"字".repeat(200));
        assert!(value.chars().count() <= SUMMARY_LIMIT + 1);
        assert!(value.ends_with('…'));
        assert_eq!(summary("**原文**"), "**原文**");
    }
}
