//! Foreground content for the ordinary session's activity drawer.

use super::session_activity::{ActivityLog, ActivityRecord, RecordKey};
use super::{FOREGROUND, MUTED, StatusAction, ink};
use crate::controls::{ControlIcon, paint_icon};
use gpui::{
    App, ClickEvent, Div, ElementId, FocusHandle, IntoElement, ParentElement, ScrollHandle, Styled,
    Window, canvas, div, px,
};
use gpui_base::Button;
use std::{collections::HashMap, f32::consts::FRAC_PI_2};

pub(super) const ROW_HEIGHT: f32 = 38.;
const BODY_PAD: f32 = 2.;

/// Focus identity belongs to a route; element identity is scoped by its parent.
#[derive(Default)]
pub(super) struct ActivityFocus {
    rows: HashMap<RecordKey, FocusHandle>,
    back: Option<FocusHandle>,
    last_list_focus: Option<FocusHandle>,
}

impl ActivityFocus {
    pub(super) fn back_handle(&mut self, cx: &App) -> &FocusHandle {
        self.back.get_or_insert_with(|| cx.focus_handle())
    }

    /// Arrow keys within this list leave the workspace's Tab shortcuts intact.
    pub(super) fn step(&self, key: &str, header_focused: bool, log: &ActivityLog,
        window: &mut Window, cx: &mut App) -> bool {
        let rows = log.records();
        if rows.is_empty() { return false; }
        let current = rows.iter().rev().position(|r| self.rows.get(&r.key).is_some_and(|h| h.is_focused(window)));
        let last = rows.len() - 1;
        let index = match (key, current, header_focused) {
            ("down" | "home", None, true) | ("home", Some(_), _) => 0,
            ("end", None, true) | ("end", Some(_), _) => last,
            ("up", Some(i), _) => i.saturating_sub(1),
            ("down", Some(i), _) => i.saturating_add(1).min(last),
            _ => return false,
        };
        let Some(row) = self.rows.get(&rows[last - index].key) else { return false; };
        row.focus(window, cx);
        true
    }

    /// Retire only activity focus when leaving its route or hiding the drawer.
    /// GPUI keeps live handles across unmounts; leave editor and other controls alone.
    pub(super) fn retire(&mut self, window: &mut Window, cx: &mut App) {
        self.last_list_focus = None;
        if self
            .back
            .as_ref()
            .is_some_and(|back| back.is_focused(window))
            || self.rows.values().any(|row| row.is_focused(window))
        {
            window.blur(cx);
        }
    }

    /// Call only for an accepted navigation, while the source can still own focus.
    pub(super) fn navigate(
        &mut self,
        previous: Option<RecordKey>,
        next: Option<RecordKey>,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !event.is_keyboard() {
            // A previously keyboard-focused activity button may be disappearing.
            // Do not restore the other activity button on pointer navigation.
            self.retire(window, cx);
            return;
        }
        // GPUI accepts a live handle before its element is mounted. The next
        // render tracks it, without a deferred callback that could outlive the route.
        match (previous, next) {
            (None, Some(key))
                if self
                    .rows
                    .get(&key)
                    .is_some_and(|row| row.is_focused(window)) =>
            {
                self.back_handle(cx).focus(window, cx);
            }
            (Some(key), None)
                if self
                    .back
                    .as_ref()
                    .is_some_and(|back| back.is_focused(window)) =>
            {
                if let Some(row) = self.rows.get(&key) {
                    self.last_list_focus = None;
                    row.focus(window, cx);
                }
            }
            _ => {}
        }
    }
}

/// Place in the parent's fixed strip, outside the detail scroll region.
pub(super) fn back(
    enabled: bool,
    forced: bool,
    button: impl Fn(ElementId, StatusAction, bool) -> Button,
) -> Button {
    button(
        "session-activity-back".into(),
        StatusAction::Records,
        enabled,
    )
    .disabled(!enabled)
    .tab_stop(enabled)
    .accessibility_label("返回活动记录")
    .self_start()
    .max_w(gpui::relative(1.))
    .py(px(2.))
    .gap(px(4.))
    .text_color(ink(forced, FOREGROUND))
    .child(chevron(FRAC_PI_2))
    .child(
        div()
            .min_w_0()
            .line_height(px(18.))
            .truncate()
            .child("返回记录"),
    )
}

/// The parent provides clipping, scrolling and the interaction gate. Pass the
/// current list viewport height, so keyboard return also works after a resize.
#[allow(clippy::too_many_arguments)]
pub(super) fn body(
    log: &ActivityLog,
    selected: Option<RecordKey>,
    interactive: bool,
    forced: bool,
    button: impl Fn(ElementId, StatusAction, bool) -> Button,
    focus: &mut ActivityFocus,
    list_scroll: &ScrollHandle,
    list_viewport_height: f32,
    window: &Window,
    cx: &App,
) -> Div {
    let foreground = ink(forced, FOREGROUND);
    let muted = ink(forced, MUTED);
    let content = div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .pl(px(4.))
        .pr(px(12.))
        .py(px(BODY_PAD))
        .whitespace_normal()
        .text_size(px(14.))
        .line_height(px(18.))
        .text_color(foreground);

    if let Some(record) = selected.and_then(|key| log.get(key)) {
        focus.last_list_focus = None;
        let detail = content
            .child(div().text_size(px(15.)).child(record.name().to_owned()))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(muted)
                    .child(source(record)),
            )
            .child(div().child(format!("输入 / 目标：{}", record.input())))
            .child(div().child(format!("结果：{}", record.result())));
        return match record.timing() {
            Some(measured) => {
                detail.child(div().text_color(muted).child(format!("耗时：{measured}")))
            }
            None => detail,
        };
    }

    if log.records().is_empty() {
        return content.text_color(muted).child("暂无活动记录");
    }

    // GPUI's forward and reverse Tab traversal both change the focused handle.
    // Sample that edge once, rather than following focus on every scroll frame.
    let current = window.focused(cx);
    let reveal =
        interactive && window.last_input_was_keyboard() && current != focus.last_list_focus;
    focus.last_list_focus = current;
    let target = focus.last_list_focus.as_ref().filter(|_| reveal);
    let rows = &mut focus.rows;
    let len = log.records().len();
    content.children(
        log.records()
            .iter()
            .rev()
            .enumerate()
            .map(|(index, record)| {
                let handle = rows.entry(record.key).or_insert_with(|| cx.focus_handle());
                if target == Some(&*handle) {
                    reveal_row(list_scroll, list_viewport_height, index, len);
                }
                let name = record.name();
                let source = source(record);
                button(
                    record_id(record.key),
                    StatusAction::Record(record.key),
                    interactive,
                )
                .disabled(!interactive)
                .tab_stop(interactive)
                .track_focus(handle)
                .accessibility_label(format!("查看详情：{name}，{source}"))
                .w_full()
                .min_w_0()
                .h(px(ROW_HEIGHT))
                .flex_none()
                .py(px(2.))
                .gap(px(6.))
                .text_color(foreground)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .line_height(px(18.))
                        .child(div().truncate().child(name.to_owned()))
                        .child(
                            div()
                                .text_size(px(13.))
                                .line_height(px(16.))
                                .text_color(muted)
                                .truncate()
                                .child(source),
                        ),
                )
                .child(chevron(-FRAC_PI_2))
            }),
    )
}

/// A new record ahead of the reader keeps the same row and intra-row offset.
pub(super) fn preserve_after_insert(scroll: &ScrollHandle, index: usize) {
    let mut offset = scroll.offset();
    if offset.y < px(0.) && index <= ((-offset.y.as_f32() - BODY_PAD).max(0.) / ROW_HEIGHT) as usize {
        offset.y -= px(ROW_HEIGHT);
        scroll.set_offset(offset);
    }
}

fn reveal_row(scroll: &ScrollHandle, viewport: f32, index: usize, len: usize) {
    if viewport <= 0. {
        return;
    }
    let mut offset = scroll.offset();
    let top = BODY_PAD + index as f32 * ROW_HEIGHT;
    let bottom = top + ROW_HEIGHT;
    let visible_top = -offset.y.as_f32();
    let desired = if top < visible_top || (viewport < ROW_HEIGHT && bottom > visible_top + viewport)
    {
        top
    } else if bottom > visible_top + viewport {
        bottom - viewport
    } else {
        return;
    };
    // Use this render's range: the old scroll handle bounds can describe a
    // different viewport (or an older number of records).
    let max = (BODY_PAD * 2. + len as f32 * ROW_HEIGHT - viewport).max(0.);
    let y = px(-desired.clamp(0., max));
    if offset.y != y {
        offset.y = y;
        scroll.set_offset(offset);
    }
}

fn source(record: &ActivityRecord) -> String {
    let source = record.source_label();
    let state = record.state_label();
    match record.key {
        RecordKey::Picker(id) => format!("#{id} · {source} · {state}"),
        RecordKey::Sample(_) => format!("{source} · {state}"),
    }
}

fn record_id(key: RecordKey) -> ElementId {
    match key {
        RecordKey::Sample(id) => {
            ElementId::NamedInteger("session-activity-sample".into(), u64::from(id))
        }
        RecordKey::Picker(id) => ElementId::NamedInteger("session-activity-picker".into(), id),
    }
}

fn chevron(rotation: f32) -> impl IntoElement {
    div().size(px(12.)).flex_none().child(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                paint_icon(ControlIcon::ChevronDown, bounds, rotation, [1.; 2], window);
            },
        )
        .size_full(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveal_moves_only_as_far_as_needed_in_either_direction() {
        let scroll = ScrollHandle::new();
        reveal_row(&scroll, 80., 10, 20);
        assert_eq!(scroll.offset().y, px(-340.));
        reveal_row(&scroll, 80., 9, 20);
        assert_eq!(scroll.offset().y, px(-340.));
        reveal_row(&scroll, 80., 8, 20);
        assert_eq!(scroll.offset().y, px(-306.));
        preserve_after_insert(&scroll, 0);
        assert_eq!(scroll.offset().y, px(-344.));
        preserve_after_insert(&scroll, 18);
        assert_eq!(scroll.offset().y, px(-344.));
    }
}
