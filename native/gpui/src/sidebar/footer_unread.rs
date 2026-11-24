use std::{collections::BTreeMap, path::Path};

use gpui::{Context, Div, FocusHandle, MouseButton, MouseUpEvent, ScrollHandle, Stateful, Window, div, prelude::*, px, rgb, rgba};
use gpui_base::Button;
use pion_ui::{animation::ScalarTransition, sidebar::SidebarMode};
use serde_json::Value;

use super::{RailLayout, SidebarView};
use crate::controls::{SmoothScrollHandle, primary_activation};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UnreadTarget {
    pub cwd: String,
    pub path: String,
    pub route: Option<String>,
    pub session_id: Option<String>,
    pub generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UnreadRow {
    pub path: String,
    pub title: String,
    pub cwd: Option<String>,
    pub target: Option<UnreadTarget>,
}

#[derive(Default)]
struct Arrival {
    generation: u64,
    cwd: Option<String>,
    session_id: Option<String>,
    title: Option<String>,
}

/// Full snapshots from the existing owner. A read applies only to the
/// completion opened by that selection, never to a later one at the same path.
#[derive(Default)]
pub(crate) struct UnreadSessions {
    arrivals: Option<BTreeMap<String, Arrival>>,
    read_here: BTreeMap<String, u64>,
    versioned: bool,
}

fn exact_path(value: &Value) -> Option<String> {
    let path = value.as_str()?;
    (Path::new(path).is_absolute() && !path.contains('\0')).then(|| path.to_owned())
}

impl UnreadSessions {
    pub fn observe(&mut self, value: &Value) {
        let entries = value.get("entries").and_then(Value::as_array);
        let versioned = entries.is_some();
        if self.versioned && !versioned { return; }
        let Some(items) = entries.or_else(|| value.as_array()) else { return; };
        let mut arrivals = BTreeMap::new();
        for item in items {
            let Some(path) = exact_path(if versioned { &item["sessionPath"] } else { item }) else { return; };
            let arrival = if versioned {
                let Some(generation) = item["generation"].as_u64().filter(|g| *g > 0 && *g <= (1 << 53) - 1) else { return; };
                let cwd = exact_path(&item["cwd"]);
                let session_id = item["sessionId"].as_str().filter(|s| !s.is_empty() && s.len() <= 512 && !s.contains('\0')).map(str::to_owned);
                let title = item["title"].as_str().filter(|s| !s.trim().is_empty()).map(str::to_owned);
                if arrivals.contains_key(&path) { return; }
                Arrival { generation, cwd, session_id, title }
            } else { Arrival::default() };
            arrivals.insert(path, arrival);
        }
        self.read_here.retain(|path, generation| arrivals.get(path).is_some_and(|a| a.generation == *generation));
        self.arrivals = Some(arrivals);
        self.versioned = versioned;
    }

    pub fn verified(&self) -> bool { self.arrivals.is_some() }

    pub fn generation(&self, path: &str) -> Option<u64> {
        let generation = self.arrivals.as_ref()?.get(path)?.generation;
        (self.read_here.get(path) != Some(&generation)).then_some(generation)
    }

    pub fn generation_for(&self, cwd: &str, path: &str, id: Option<&str>) -> Option<u64> {
        let entry = self.arrivals.as_ref()?.get(path)?;
        if entry.cwd.as_deref().is_some_and(|known| known != cwd)
            || entry.session_id.as_deref().is_some_and(|known| Some(known) != id) { return None; }
        self.generation(path)
    }

    pub fn read(&mut self, path: &str, generation: u64) {
        if self.generation(path) == Some(generation) { self.read_here.insert(path.into(), generation); }
    }

    pub fn rows(&self, routes: impl Iterator<Item = (UnreadTarget, String)>) -> Vec<UnreadRow> {
        let mut by_path = BTreeMap::new();
        for (target, title) in routes {
            let Some(arrival) = self.arrivals.as_ref().and_then(|a| a.get(&target.path)) else { continue; };
            if arrival.cwd.as_ref().is_some_and(|cwd| cwd != &target.cwd)
                || arrival.session_id.as_ref().is_some_and(|id| target.session_id.as_ref() != Some(id)) { continue; }
            by_path.entry(target.path.clone()).and_modify(|entry| *entry = None).or_insert(Some((target, title)));
        }
        self.arrivals.iter().flatten().filter_map(|(path, arrival)| {
            let generation = self.generation(path)?;
            let (target, title) = by_path.remove(path).flatten().map_or_else(|| {
                let target = arrival.cwd.as_ref().zip(arrival.session_id.as_ref()).map(|(cwd, id)| UnreadTarget {
                    cwd: cwd.clone(), path: path.clone(), route: None, session_id: Some(id.clone()), generation,
                });
                (target, arrival.title.clone().unwrap_or_else(|| path.clone()))
            }, |(mut target, title)| { target.generation = generation; (Some(target), title) });
            let cwd = arrival.cwd.clone().or_else(|| target.as_ref().map(|t| t.cwd.clone()));
            Some(UnreadRow { path: path.clone(), title, cwd, target })
        }).collect()
    }
}

pub(super) struct UnreadView {
    rows: Vec<UnreadRow>,
    verified: bool,
    pub(super) armed: bool,
    open: bool,
    pub(super) anchor: FocusHandle,
    list: FocusHandle,
    scroll: SmoothScrollHandle,
    hover: BTreeMap<String, ScalarTransition>,
}

impl UnreadView {
    pub(super) fn new(cx: &mut Context<SidebarView>) -> Self {
        Self { rows: vec![], verified: false, armed: false, open: false, anchor: cx.focus_handle(), list: cx.focus_handle(),
            scroll: SmoothScrollHandle::new(ScrollHandle::new()), hover: BTreeMap::new() }
    }

    pub(super) fn count(&self) -> usize { self.rows.len() }
    pub(super) fn open(&self) -> bool { self.open }
}

impl SidebarView {
    pub(crate) fn set_unread_rows(&mut self, rows: Vec<UnreadRow>, verified: bool, cx: &mut Context<Self>) {
        if self.unread.rows == rows && self.unread.verified == verified { return; }
        self.unread.hover.retain(|path, _| rows.iter().any(|row| &row.path == path && row.target.is_some()));
        self.unread.rows = rows;
        self.unread.verified = verified;
        cx.notify();
    }

    pub(super) fn unread_enabled(&self, window: &Window, cx: &gpui::App) -> bool {
        self.tree.is_backend() && !self.panel_open && !self.motion.is_animating()
            && !self.project_dialog_open()
            && window.is_visible() && window.is_window_active() && !cx.has_active_drag()
            && gpui_base::active_focus_trap(window, cx).is_none()
            && RailLayout::new(window.viewport_size().height.into()).content_bottom > 48.
    }

    pub(super) fn close_unread(&mut self) {
        self.unread.armed = false;
        self.unread.open = false;
        self.unread.scroll.cancel();
        self.unread.hover.clear();
    }

    pub(super) fn advance_unread(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.unread_enabled(window, cx) {
            self.close_unread();
            if self.unread.list.contains_focused(window, cx) { window.blur(cx); }
        }
        self.unread.scroll.set_animation_enabled(self.unread.open && !self.reduced && !self.forced_colors);
        self.unread.hover.values_mut().any(|fade| fade.active(self.now))
    }

    pub(super) fn toggle_unread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.unread_enabled(window, cx) { return; }
        if self.unread.open {
            self.close_unread();
            self.unread.anchor.focus(window, cx);
        } else {
            self.dismiss_pending();
            self.unread.open = true;
            self.unread.list.focus(window, cx);
        }
        cx.notify(); window.refresh();
    }

    pub(super) fn unread_mouse_up(&mut self, _: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.unread.armed) { return; }
        window.prevent_default(); cx.stop_propagation();
        self.toggle_unread(window, cx);
    }

    /// Adopt the normal Sessions pane when an unread row was explicitly chosen
    /// from the Bot rail or Settings. The mode ring's own bindings stay intact.
    pub(crate) fn show_unread_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_unread();
        self.unread.anchor.focus(window, cx);
        self.now = self.clock.advance(self.started.elapsed(), self.running);
        self.motion.request(self.now, SidebarMode::Sessions, self.row_count());
        self.refresh_flight(window, cx);
    }

    pub(super) fn render_unread(&mut self, layout: RailLayout, height: f32, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.unread.open { return None; }
        let top = layout.anchor_y - layout.anchor_hit * 0.5;
        if top <= 48. { return None; }
        let scroll = self.unread.scroll.clone();
        let ink = rgb(if self.forced_colors { 0xffffff } else { 0xe8f4f5 });
        let mut items = footer_scroll("unread-scroll", top, &scroll);
        for row in &self.unread.rows {
            let target = row.target.clone();
            let path = row.path.clone();
            let gain = self.unread.hover.get_mut(&path).map_or(0., |fade| fade.sample(self.now));
            let meta = row.cwd.as_ref().map_or_else(|| row.path.clone(), |cwd| format!("{cwd} · {}", row.path));
            let label = format!("{}，{meta}，{}", row.title, row.path);
            items = items.child(div().id((gpui::ElementId::from("unread-row-hit"), path.clone())).w_full()
                .when(target.is_some(), |d| d.on_hover(cx.listener(move |this, over, window, cx| {
                    if !this.unread.open || !this.unread_enabled(window, cx) { return; }
                    this.now = this.clock.advance(this.started.elapsed(), this.running);
                    this.unread.hover.entry(path.clone()).or_insert_with(|| ScalarTransition::new(0.))
                        .retarget(this.now, if *over { 1. } else { 0. }, if this.reduced || this.forced_colors { 0. } else if *over { 0.16 } else { 0.22 });
                    cx.notify(); window.refresh();
                })))
                .child(Button::new((gpui::ElementId::from("unread-row"), row.path.clone())).w_full().h_auto().justify_start().rounded(px(5.))
                    .bg(rgba(0x9bd8ff00 | (gain * 58.).round() as u32)).text_color(ink).text_size(px(13.))
                    .focus_visible(|s| s.underline()).disabled(target.is_none()).accessibility_label(label)
                    .child(footer_row(&row.title, &meta)).on_click(cx.listener(move |this, event, window, cx| {
                        if !primary_activation(event) || !this.unread.open || !this.unread_enabled(window, cx) { return; }
                        if let Some(target) = &target {
                            this.shared.borrow_mut().unread_jump = Some(target.clone());
                            window.refresh();
                        }
                    }))));
        }
        let status = if !self.unread.verified { "未读列表尚未同步".to_owned() }
            else if self.unread.rows.is_empty() { "暂无未读会话".to_owned() }
            else { format!("未读会话 · {}", self.unread.count()) };
        Some(footer_popover("unread-list", height - top + 4., self.forced_colors, Some(&status), items)
            .track_focus(&self.unread.list).tab_stop(false)
            .on_mouse_down_out(cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                if event.button != MouseButton::Middle { this.close_unread(); cx.notify(); }
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    this.toggle_unread(window, cx);
                    cx.stop_propagation(); window.prevent_default();
                }
            })))
    }
}

pub(super) fn footer_scroll(id: &'static str, top: f32, scroll: &SmoothScrollHandle) -> Stateful<Div> {
    div().id(id).flex().flex_col().gap(px(2.)).p(px(4.))
        .max_h(px((top - 46.).min(250.))).overflow_y_scroll().track_scroll(&scroll.native())
        .child(scroll.wheel_listener(false, |_| None))
}

pub(super) fn footer_row(title: &str, meta: &str) -> Div {
    div().w_full().min_w(px(0.)).flex().flex_col().py(px(4.)).px(px(6.))
        .child(div().truncate().child(title.to_owned()))
        .child(div().truncate().text_size(px(11.)).child(meta.to_owned()))
}

pub(super) fn footer_popover(id: &'static str, bottom: f32, forced: bool, status: Option<&str>, items: Stateful<Div>) -> Stateful<Div> {
    div().id(id).absolute().bottom(px(bottom)).left(px(4.)).right(px(4.)).block_mouse_except_scroll()
        .rounded(px(7.)).border_1().border_color(rgb(if forced { 0xffffff } else { 0x487184 }))
        .bg(rgb(if forced { 0x000000 } else { 0x182932 })).text_color(rgb(if forced { 0xffffff } else { 0xe8f4f5 }))
        .children(status.map(|text| div().p(px(5.)).text_size(px(11.)).child(text.to_owned())))
        .child(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn count_and_rows_share_the_snapshot_and_explicit_acknowledgement() {
        let mut unread = UnreadSessions::default();
        unread.observe(&json!(["/data/a", "/data/a", "/data/b"]));
        let target = UnreadTarget { cwd: "/project".into(), path: "/data/a".into(), route: Some("exact-a".into()),
            session_id: Some("sdk-a".into()), generation: 0 };
        let rows = unread.rows([(target.clone(), "标题".into())].into_iter());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].target, Some(target.clone()));
        assert!(rows[1].target.is_none());
        assert!(unread.rows([(target.clone(), "标题".into()), (target, "重复".into())].into_iter())[0].target.is_none());
        unread.observe(&json!([null]));
        assert_eq!(unread.rows(std::iter::empty()).len(), 2);
        unread.read("/data/a", 0);
        assert_eq!(unread.rows(std::iter::empty()).len(), 1);
        unread.observe(&json!(["/data/b"]));
        unread.observe(&json!(["/data/a", "/data/b"]));
        assert_eq!(unread.rows(std::iter::empty()).len(), 2);
    }

    #[test]
    fn a_new_completion_on_the_same_path_reappears_and_survives_an_old_read() {
        let mut unread = UnreadSessions::default();
        let snapshot = |generation| json!({"entries": [
            {"sessionPath": "/data/a", "cwd": "/foreign", "sessionId": "sdk-a", "generation": generation},
            {"sessionPath": "/data/b", "cwd": "/known", "generation": 1}
        ]});
        unread.observe(&snapshot(2));
        let rows = unread.rows(std::iter::empty());
        assert_eq!(rows[0].target.as_ref().unwrap().cwd, "/foreign");
        assert_eq!(rows[1].cwd.as_deref(), Some("/known"));
        assert!(rows[1].target.is_none());
        assert_eq!(unread.generation_for("/other", "/data/a", Some("sdk-a")), None);
        unread.read("/data/a", 2);
        unread.observe(&snapshot(2));
        assert_eq!(unread.rows(std::iter::empty()).len(), 1);
        unread.observe(&snapshot(3));
        unread.read("/data/a", 2);
        assert_eq!(unread.rows(std::iter::empty()).len(), 2);
        assert_eq!(unread.generation("/data/a"), Some(3));
    }
}
