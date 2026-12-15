//! Read-only generic tool disclosure. The workspace supplies admitted display
//! records; the only mutable state here is window-local presentation.
use std::{cell::RefCell, collections::{HashMap, HashSet}, rc::Rc};

use gpui::{App, Div, SharedString, Window, div, prelude::*, px, rgb};
use gpui_base::Button;
use pion_native_dev::history_projection::match_tool_groups;
use super::{BackendRow, FOREGROUND, MUTED, history_image_strip::ToolStrip, ink, status_disclosure::Disclosure};
use crate::{backend_chat::{ToolImageSource, ToolOutputSource}, composer_view::MainView, controls::primary_activation};

#[derive(Clone, Debug, Default)]
pub(crate) struct ImageIntents(Rc<RefCell<Vec<(ToolImageSource, bool)>>>, Rc<RefCell<Vec<ToolOutputSource>>>);
impl PartialEq for ImageIntents {
    fn eq(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
}
impl Eq for ImageIntents {}
impl ImageIntents {
    pub(crate) fn take_outputs(&self) -> Vec<ToolOutputSource> { self.1.take() }
    pub(crate) fn take(&self) -> Vec<(ToolImageSource, bool)> { self.0.take() }
    fn queue(&self, source: ToolImageSource, open: bool) {
        let mut intents = self.0.borrow_mut();
        // A hide must retire any earlier pending preview even if the fold
        // reopens before the workspace's next poll.
        if !open { intents.retain(|(queued, _)| queued != &source); }
        intents.push((source, open));
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Call {
    pub id: Option<String>,
    pub name: String,
    pub path: Option<String>,
    pub parameters: Option<String>,
    pub status: Status,
    pub detail: Detail,
    pub images: Option<ToolStrip>,
    pub image_source: Option<ToolImageSource>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status { Unknown, Running, Success, Failed }
impl Status {
    fn label(self) -> &'static str {
        match self { Self::Unknown => "状态未知", Self::Running => "执行中", Self::Success => "已完成", Self::Failed => "失败" }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Detail {
    Unavailable,
    ImagePreviewSeparate,
    Summary(std::sync::Arc<str>),
    Deferred(ToolOutputSource, Box<Detail>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Scope {
    pub epoch: u64,
    pub selection: u64,
    pub source: Option<Rc<str>>,
    pub leaf: Option<Rc<str>>,
}

impl Scope {
    fn can_reconcile(&self, next: &Self) -> bool {
        self.epoch == next.epoch && self.selection == next.selection
            // Permit initial live-to-disk convergence. Once known, a changed
            // opaque source may be a replacement; we have no append proof here.
            && (self.source.is_none() || (self.source == next.source && self.leaf == next.leaf))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Group {
    scope: Scope,
    pub(super) key: u64,
    user_key: Option<u64>,
    calls: Vec<Call>,
    summary: String,
    badges: String,
    image_intents: Option<ImageIntents>,
}
impl Group {
    pub(crate) fn new(scope: Scope, calls: Vec<Call>) -> Self {
        let mut seen = HashSet::new();
        let mut paths = [HashSet::new(), HashSet::new()];
        let mut counts = [0; 5];
        let mut status = [HashSet::new(), HashSet::new(), HashSet::new(), HashSet::new()];
        for (index, call) in calls.iter().enumerate() {
            let id = call.id.as_deref().ok_or(index);
            status[call.status as usize].insert(id);
            if !seen.insert(id) { continue; }
            let category = match call.name.as_str() {
                "read" => 0, "edit" | "write" => 1,
                "grep" | "find" | "tool_search" | "web_search" => 2,
                "bash" | "powershell" => 4, _ => 3,
            };
            match call.path.as_deref().filter(|path| category < 2 && !path.is_empty()) {
                Some(path) => { paths[category].insert(path); }
                None => counts[category] += 1,
            }
        }
        let mut labels = Vec::new();
        for (i, verb) in ["读取", "编辑", "搜索", "其他工具", "终端"].into_iter().enumerate() {
            if i < 2 && !paths[i].is_empty() { labels.push(format!("{verb}{}个文件", paths[i].len())); }
            if counts[i] > 0 {
                labels.push(format!("{verb}{}次{}", counts[i], if i < 2 { "（路径未知）" } else { "" }));
            }
        }
        let mut badges = Vec::new();
        for kind in [Status::Running, Status::Failed, Status::Unknown] {
            let count = status[kind as usize].len();
            if count != 0 { badges.push(format!("{} {count}", kind.label())); }
        }
        Self { scope, key: 0, summary: format!("{} 次工具调用 · {}", seen.len(), labels.join(" · ")),
            badges: badges.join(" · "), calls, image_intents: None, user_key: None }
    }

    pub(crate) fn with_user_key(mut self, user_key: Option<u64>) -> Self {
        self.user_key = user_key;
        self
    }

    pub(crate) fn user_key(&self) -> Option<u64> { self.user_key }

    pub(super) fn belongs_to_turn(&self, turn: Option<u64>) -> bool {
        turn.is_some() && self.user_key() == turn
    }

    pub(crate) fn with_image_intents(mut self, intents: ImageIntents) -> Self {
        self.image_intents = Some(intents);
        self
    }

    pub(super) fn hide_previews(&self, states: &States) {
        let Some(intents) = &self.image_intents else { return; };
        let mut states = states.borrow_mut();
        let Some(state) = states.get_mut(&self.key) else { return; };
        for (key, call) in self.call_keys().into_iter().zip(&self.calls) {
            if let Some(source) = &call.image_source
                && state.details.remove(&key).is_some_and(|fold| fold.pose.open)
            { intents.queue(source.clone(), false); }
        }
    }

    pub(super) fn retire_turn(&self, states: &States) {
        self.hide_previews(states);
        if let Some(state) = states.borrow_mut().get_mut(&self.key) { state.suspend(); }
    }

    fn ids(&self) -> Vec<String> { self.calls.iter().filter_map(|call| call.id.clone()).collect() }

    // Image pixels do not participate in group matching. Inline disclosure
    // state is scoped to the exact SDK owner/call/result tuple.
    fn same_calls(&self, other: &Self) -> bool {
        self.calls.len() == other.calls.len() && self.calls.iter().zip(&other.calls).all(|(a, b)| {
            a.id == b.id && a.name == b.name && a.path == b.path && a.parameters == b.parameters && a.status == b.status && a.detail == b.detail
                && a.images.as_ref().and_then(ToolStrip::inline_result) == b.images.as_ref().and_then(ToolStrip::inline_result)
        })
    }

    fn call_keys(&self) -> Vec<CallKey> {
        let mut counts = HashMap::new();
        for id in self.calls.iter().filter_map(|call| call.id.as_deref()) { *counts.entry(id).or_insert(0) += 1; }
        self.calls.iter().enumerate().map(|(i, call)| match &call.id {
            Some(id) if counts[id.as_str()] == 1 => {
                match call.images.as_ref().and_then(ToolStrip::inline_result) {
                    Some((assistant, result)) => CallKey::Inline(assistant.clone(), id.clone(), result.clone()),
                    None => CallKey::Real(id.clone()),
                }
            }
            _ => CallKey::Local(i),
        }).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum CallKey { Real(String), Inline(String, String, String), Local(usize) }
impl CallKey {
    fn element_id(&self, group: u64) -> String {
        match self {
            Self::Real(id) => format!("tool-group-{group}-call-real-{id}"),
            Self::Inline(assistant, call, result) => format!("tool-group-{group}-call-inline-{assistant:?}-{call:?}-{result:?}"),
            Self::Local(i) => format!("tool-group-{group}-call-local-{i}"),
        }
    }
}

pub(super) type States = Rc<RefCell<HashMap<u64, State>>>;

/// Preserve the earliest unused old group that shares a real ID. Never use
/// anonymous rows, text, or output to match a group across publications.
pub(super) fn reconcile(old: &[BackendRow], new: &mut [BackendRow], serial: &mut u64, states: &States) {
    let previous: Vec<_> = old.iter().filter_map(|row| row.tool_group.as_deref()).collect();
    let groups: Vec<_> = new.iter_mut().filter_map(|row| row.tool_group.as_mut()).collect();
    if previous.len() == groups.len() && previous.iter().zip(&groups).all(|(a, b)| a.scope == b.scope && a.user_key == b.user_key && a.same_calls(b)) {
        for (old, new) in previous.into_iter().zip(groups) { Rc::make_mut(new).key = old.key; }
        return;
    }
    let prior = previous.iter().map(|g| g.ids()).collect::<Vec<_>>();
    let following = groups.iter().map(|g| g.ids()).collect::<Vec<_>>();
    let same_scope = previous.first().zip(groups.first()).is_some_and(|(a, b)| a.scope.can_reconcile(&b.scope));
    let mut matches = vec![None; groups.len()];
    if same_scope {
        let mut prior_turns = HashMap::<_, Vec<usize>>::new();
        let mut next_turns = HashMap::<_, Vec<usize>>::new();
        for (i, group) in previous.iter().enumerate() { prior_turns.entry(group.user_key).or_default().push(i); }
        for (i, group) in groups.iter().enumerate() { next_turns.entry(group.user_key).or_default().push(i); }
        for (turn, next) in next_turns {
            let old = prior_turns.get(&turn).map_or(&[][..], Vec::as_slice);
            let before = old.iter().map(|&i| prior[i].clone()).collect::<Vec<_>>();
            let after = next.iter().map(|&i| following[i].clone()).collect::<Vec<_>>();
            for (i, matched) in next.into_iter().zip(match_tool_groups(&before, &after)) {
                matches[i] = matched.map(|j| old[j]);
            }
        }
    }
    let mut states = states.borrow_mut();
    let mut retained = HashSet::new();
    for (group, matched) in groups.into_iter().zip(matches) {
        let group = Rc::make_mut(group);
        group.key = if let Some(i) = matched { previous[i].key } else {
            *serial = serial.checked_add(1).expect("tool group display keys exhausted");
            *serial
        };
        retained.insert(group.key);
        if let Some(state) = states.get_mut(&group.key) {
            let admitted: HashSet<_> = group.call_keys().into_iter().filter(|id| matches!(id, CallKey::Real(_) | CallKey::Inline(..))).collect();
            let unchanged = matched.is_some_and(|i| previous[i].same_calls(group));
            // An already expanded live call may acquire its history result later.
            if !unchanged && state.group.pose.open && let Some(intents) = &group.image_intents {
                for (key, call) in group.call_keys().into_iter().zip(&group.calls) {
                    if state.details.get(&key).is_some_and(|fold| fold.pose.open)
                        && let Detail::Deferred(source, _) = &call.detail {
                        intents.1.borrow_mut().push(source.clone());
                    }
                }
            }
            state.details.retain(|id, _| admitted.contains(id) || (unchanged && matches!(id, CallKey::Local(_))));
        }
    }
    states.retain(|key, _| retained.contains(key));
}

#[test]
fn detail_reverses_in_place_and_keeps_outgoing_ink_until_closed() {
    let mut fold = Fold::default();
    fold.toggle(false);
    fold.waiting_layout = false;
    fold.advance(0.07, false);
    let mid = fold.amount(false);
    assert!(mid > 0. && mid < 1.);
    fold.toggle(false);
    assert!(fold.visible(false) && !fold.pose.open);
    assert_eq!(fold.amount(false), mid);
    fold.advance(0.15, false);
    assert!(!fold.visible(false));
}

#[derive(Default)]
struct Fold {
    pose: Disclosure,
    // New content has its real layout immediately; do not fade it in until
    // the owning drawer has measured the updated layout.
    waiting_layout: bool,
}
impl Fold {
    fn toggle(&mut self, immediate: bool) {
        let open = !self.pose.open;
        self.pose.set_open(open, immediate);
        self.waiting_layout = open && !immediate;
    }
    fn visible(&self, immediate: bool) -> bool { self.pose.open || !immediate && self.pose.amount > 0. }
    fn amount(&self, immediate: bool) -> f32 { if immediate { 1. } else { self.pose.amount } }
    fn advance(&mut self, dt: f64, immediate: bool) -> (bool, bool) {
        if self.waiting_layout && !immediate { return (false, true); }
        if immediate { self.waiting_layout = false; }
        let changed = self.pose.advance(dt, immediate);
        (changed, self.pose.moving())
    }
}

#[derive(Default)]
pub(super) struct State {
    group: Fold,
    details: HashMap<CallKey, Fold>,
    // GPUI refreshes on mouse-down; admission must survive that repaint.
    pressed: Option<(u64, Option<CallKey>, gpui::Point<gpui::Pixels>)>,
}
impl State {
    fn take_press(&mut self, generation: u64) -> Option<(u64, Option<CallKey>, gpui::Point<gpui::Pixels>)> {
        if self.pressed.as_ref().is_some_and(|(current, _, _)| *current == generation) { self.pressed.take() } else { None }
    }

    pub(super) fn advance(&mut self, dt: f64, immediate: bool) -> (bool, bool) {
        let (mut changed, mut moving) = self.group.advance(dt, immediate);
        if self.group.pose.open {
            for detail in self.details.values_mut() {
                let (c, m) = detail.advance(dt, immediate);
                changed |= c;
                moving |= m;
            }
        }
        (changed, moving)
    }

    pub(super) fn suspend(&mut self) {
        self.pressed = None;
        self.advance(0., true);
    }

    pub(super) fn layout_applied(&mut self) {
        self.group.waiting_layout = false;
        for detail in self.details.values_mut() { detail.waiting_layout = false; }
    }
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
impl Controls {
    fn button(&self, model: &Group, call: Option<CallKey>, label: String, open: bool,
        image_sources: Vec<(CallKey, ToolImageSource)>, output: Option<ToolOutputSource>,
    ) -> Button {
        let group = model.key;
        let user_key = model.user_key();
        let image_intents = model.image_intents.clone();
        let id = call.as_ref().map_or_else(|| format!("tool-group-{group}"), |key| key.element_id(group));
        let this = self.clone();
        let owner = self.owner.clone();
        let press_states = self.states.clone();
        let press_call = call.clone();
        let generation = self.generation;
        Button::new(SharedString::from(id)).accessibility_label(label).aria_expanded(open)
            .disabled(!self.enabled).tab_stop(self.enabled)
            .w_full().min_w_0().h_auto().min_h(px(34.)).text_size(px(18.)).line_height(px(26.)).px_2().gap_2().justify_start().border_0().rounded(px(5.))
            .when(self.forced, |button| button.border_1().border_color(rgb(0xffffff)))
            .text_color(ink(self.forced, FOREGROUND)).focus_visible(|style| style.underline())
            .when(self.enabled, |button| button.cursor_pointer().capture_any_mouse_down(move |event, window, cx| {
                // Match the composer disclosure's mouse admission. Focus alone
                // has no action, and an editor keeping its IME keeps its focus.
                window.prevent_default();
                let armed = event.button == gpui::MouseButton::Left && window.is_window_active() && !cx.has_active_drag()
                    && gpui_base::active_focus_trap(window, cx).is_none()
                    && owner.update(cx, |view, cx| view.tool_drawer_current(user_key, generation, window, cx)).unwrap_or(false);
                if armed {
                    press_states.borrow_mut().entry(group).or_default().pressed = Some((generation, press_call.clone(), event.position));
                } else if let Some(state) = press_states.borrow_mut().get_mut(&group) {
                    let _ = state.take_press(generation);
                }
                if !armed { cx.stop_propagation(); }
            }))
            .on_click(move |event, window: &mut Window, cx: &mut App| {
                if let gpui::ClickEvent::Mouse(click) = event {
                    let press = this.states.borrow_mut().get_mut(&group).and_then(|state| state.take_press(this.generation));
                    if press != Some((this.generation, call.clone(), click.down.position)) { return; }
                }
                if !this.enabled || !primary_activation(event) || !window.is_visible() || !window.is_window_active()
                    || cx.has_active_drag() || gpui_base::active_focus_trap(window, cx).is_some() { return; }
                let _ = this.owner.update(cx, |view, cx| {
                    if !view.tool_drawer_current(user_key, this.generation, window, cx) { return; }
                    let mut states = this.states.borrow_mut();
                    let state = states.entry(group).or_default();
                    match &call {
                        None => state.group.toggle(this.immediate),
                        Some(key) if state.group.pose.open => state.details.entry(key.clone()).or_default().toggle(this.immediate),
                        Some(_) => return,
                    }
                    if let Some(intents) = &image_intents {
                        if let (Some(source), Some(key)) = (&output, &call)
                            && state.details.get(key).is_some_and(|fold| fold.pose.open) {
                            intents.1.borrow_mut().push(source.clone());
                        }
                        for (key, source) in &image_sources {
                            if call.is_some() {
                                let visible = state.details.get(key).is_some_and(|f| f.pose.open);
                                intents.queue(source.clone(), visible);
                            } else if !state.group.pose.open {
                                state.details.remove(key);
                                intents.queue(source.clone(), false);
                            }
                        }
                    }
                    cx.stop_propagation();
                    cx.notify();
                });
                window.refresh();
            })
    }
}

pub(super) fn render(group: &Group, controls: Controls,
    mut track_image: impl FnMut(&std::sync::Arc<gpui::RenderImage>),
) -> Div {
    let states = controls.states.borrow();
    let state = states.get(&group.key);
    let open = state.is_some_and(|state| state.group.pose.open);
    let verb = if open { "收起" } else { "展开" };
    let forced = controls.forced;
    let heading = if group.badges.is_empty() { group.summary.clone() } else { format!("{} · {}", group.summary, group.badges) };
    // Keep outgoing ink for the glide, but release input on the closing click.
    let visible = state.is_some_and(|s| s.group.visible(controls.immediate));
    let keys = if visible { group.call_keys() } else { Vec::new() };
    let group_sources = keys.iter().zip(&group.calls).filter_map(|(key, call)| {
        state?.details.get(key).filter(|fold| fold.pose.open)?;
        Some((key.clone(), call.image_source.clone()?))
    }).collect();
    let mut surface = div().w_full().min_w_0().flex().flex_col().gap_2()
        .text_size(px(17.)).line_height(px(25.)).text_color(ink(forced, FOREGROUND))
        .child(controls.button(group, None, format!("{verb}工具组：{heading}"), open, group_sources, None)
            .child(if open { "▾" } else { "▸" })
            .child(div().flex_1().min_w_0().flex().flex_col().items_start()
                .child(div().w_full().child(group.summary.clone()))
                .when(!group.badges.is_empty(), |d| d.child(div().w_full().text_color(ink(forced, MUTED)).child(group.badges.clone())))));
    if let Some(state) = state.filter(|_| visible) {
        let amount = state.group.amount(controls.immediate);
        // `states` borrows through `controls.states` until the end of render.
        let nested = Controls { enabled: controls.enabled && open && amount == 1., ..controls.clone() };
        let mut items = div().w_full().min_w_0().pl(px(24.)).flex().flex_col().gap_2();
        for (index, (call, key)) in group.calls.iter().zip(keys).enumerate() {
            let fold = state.details.get(&key);
            let shown = fold.is_some_and(|fold| fold.pose.open);
            let name = if call.name.is_empty() { "未知工具".to_owned() } else { safe_text(&call.name) };
            let mut title = format!("{} · {name}", index + 1);
            if let Some(path) = &call.path { title.push_str(&format!(" · {}", safe_text(path))); }
            let badge = call.status.label();
            let verb = if shown { "收起" } else { "展开" };
            let sources = call.image_source.iter().map(|s| (key.clone(), s.clone())).collect();
            let output = if let Detail::Deferred(source, _) = &call.detail { Some(source.clone()) } else { None };
            items = items.child(nested.button(group, Some(key.clone()), format!("{verb}工具详情：{title} · {badge}"), shown, sources, output)
                .child(if shown { "▾" } else { "▸" })
                .child(div().min_w_0().flex_1().flex().flex_col().items_start()
                    .child(div().w_full().truncate().child(title))
                    .child(div().w_full().text_color(ink(forced, MUTED)).child(badge))));
            if let Some(fold) = fold.filter(|f| f.visible(nested.immediate)) {
                let images = call.images.as_ref().filter(|strip| strip.inline_result().is_none() || matches!(&key, CallKey::Inline(..)));
                let mut detail = detail_body(call, images.is_some(), forced);
                if let Some(images) = images {
                    let id = SharedString::from(format!("images-for-{}", key.element_id(group.key)));
                    detail = detail.child(images.render(id, ink(forced, MUTED), forced, &mut track_image));
                }
                items = items.child(super::status_disclosure::detail(format!("detail-{}", key.element_id(group.key)),
                    fold.amount(nested.immediate), detail));
            }
        }
        surface = surface.child(super::status_disclosure::detail(("group-reveal", group.key), amount, items));
    }
    surface
}

pub(crate) fn operation(name: &str) -> String {
    match name {
        "read" => "读取文件", "write" => "写入文件", "edit" => "修改文件",
        "ls" => "列出目录", "find" => "查找文件", "grep" => "搜索文件内容",
        "bash" | "powershell" => "执行终端命令", "codemode" => "执行脚本",
        "tool_search" => "查找工具", "web_search" => "搜索网页", "fetch_content" => "读取网页",
        "oneiron_task" => "更新任务记录", "oneiron_subagents" => "调度子代理",
        "oneiron_ask_user" => "向用户提问", "oneiron_generate_image" => "生成图片",
        _ => return safe_text(name),
    }.to_owned()
}

fn detail_body(call: &Call, has_images: bool, forced: bool) -> Div {
    let mut detail = &call.detail;
    while let Detail::Deferred(_, fallback) = detail { detail = fallback; }
    let body = match detail {
        Detail::Unavailable | Detail::ImagePreviewSeparate if has_images => None,
        Detail::Unavailable | Detail::ImagePreviewSeparate => match call.status {
            Status::Success | Status::Failed => Some("本次结果未附可展示的文本".into()),
            _ => None,
        },
        Detail::Deferred(..) => unreachable!(),
        Detail::Summary(summary) => Some(safe_text(summary)),
    };
    // Paint admitted text only. No Markdown, terminal parsing, URLs or selection actions.
    let action = operation(&call.name);
    let phase = match call.status {
        Status::Running => format!("正在{action}…"),
        Status::Success => format!("{action} · 执行成功"),
        Status::Failed => format!("{action} · 执行失败"),
        Status::Unknown => format!("{action} · 尚无执行结果"),
    };
    div().w_full().min_w_0().pl(px(26.)).pr_2().flex().flex_col().whitespace_normal().text_color(ink(forced, FOREGROUND))
        .child(div().w_full().font_weight(gpui::FontWeight::SEMIBOLD).child(phase))
        .when_some(call.path.as_deref(), |d, path| d.child(div().w_full().child(format!("目标 · {}", safe_text(path)))))
        .when_some(call.parameters.as_deref(), |d, parameters| d.child(div().w_full().child(safe_text(parameters))))
        .when(body.is_some() || has_images, |d| d.child(div().mt_1().text_color(ink(forced, MUTED))
            .child(if call.status == Status::Running { "执行进度" } else { "输出" })))
        .when_some(body, |detail, body| detail.children(body.split('\n').map(|line| {
            // Keep actual blank lines and wrap text in the existing disclosure.
            div().w_full().min_w_0().child(if line.is_empty() { " ".to_owned() } else { line.to_owned() })
        })))
}

fn safe_text(text: &str) -> String {
    text.chars().map(|c| if c.is_control() && !matches!(c, '\n' | '\t') { '�' } else { c }).collect()
}

#[test]
fn same_call_ids_reconcile_within_their_real_user_turn() {
    let row = |user_key| BackendRow {
        user: false, text: String::new(), latest_page: true, sdk_id: None, render_key: None,
        message_time: None, turn_time: None, turn_files: None, user_images: None, reasoning_summary: None,
        tool_group: Some(Rc::new(Group::new(Scope { epoch: 1, selection: 1, source: None, leaf: None },
            vec![Call { id: Some("shared-call".into()), name: "bash".into(), path: None, parameters: None,
                status: Status::Success, detail: Detail::Unavailable, images: None, image_source: None }])
            .with_user_key(Some(user_key)))),
    };
    let states = States::default();
    let mut serial = 0;
    let key = |row: &BackendRow| row.tool_group.as_ref().unwrap().key;
    let mut first = [row(1), row(2)];
    reconcile(&[], &mut first, &mut serial, &states);
    let (a, b) = (key(&first[0]), key(&first[1]));
    states.borrow_mut().entry(a).or_default().group.toggle(true);
    let mut swapped = [row(2), row(1)];
    reconcile(&first, &mut swapped, &mut serial, &states);
    assert_eq!((key(&swapped[0]), key(&swapped[1])), (b, a));
    assert!(states.borrow()[&a].group.pose.open);
    let mut another = [row(3)];
    reconcile(&swapped, &mut another, &mut serial, &states);
    assert!(![a, b].contains(&key(&another[0])));
    assert!(states.borrow().is_empty());
    let mut fourth = [row(4)];
    reconcile(&another, &mut fourth, &mut serial, &states);
    assert_ne!(key(&another[0]), key(&fourth[0]));
}

#[test]
fn occurrence_reuses_call_identity_only_within_the_admitted_source() {
    let row = |source, status| BackendRow {
        user: false, text: String::new(), latest_page: true, sdk_id: None, render_key: None,
        message_time: None, turn_time: None, turn_files: None, user_images: None, reasoning_summary: None,
        tool_group: Some(Rc::new(Group::new(
            Scope { epoch: 1, selection: 1, source, leaf: Some(Rc::from("leaf")) },
            vec![Call { id: Some("call".into()), name: "bash".into(), path: None, parameters: None,
                status, detail: Detail::Unavailable, images: None, image_source: None }],
        ))),
    };
    let states = States::default();
    let mut serial = 0;
    let mut first = [row(Some(Rc::from("first")), Status::Running)];
    assert_eq!(first[0].tool_group.as_ref().unwrap().user_key(), None);
    reconcile(&[], &mut first, &mut serial, &states);
    let group = first[0].tool_group.as_ref().unwrap();
    let key = group.key;
    let position = Default::default();
    {
        let mut states = states.borrow_mut();
        let state = states.entry(key).or_default();
        state.group.toggle(true);
        state.pressed = Some((1, None, position));
    }
    group.retire_turn(&states);
    {
        let mut states = states.borrow_mut();
        let state = states.get_mut(&key).unwrap();
        assert!(state.group.pose.open);
        assert!(state.take_press(1).is_none());
        state.pressed = Some((3, None, position));
        assert!(state.take_press(1).is_none());
        assert_eq!(state.take_press(3), Some((3, None, position)));
    }
    let mut preview = first.clone();
    let group = Rc::make_mut(preview[0].tool_group.as_mut().unwrap());
    group.calls[0].images = ToolStrip::new(std::iter::empty(), Some("图片预览不可用。".into()));
    reconcile(&first, &mut preview, &mut serial, &states);
    assert_eq!(preview[0].tool_group.as_ref().unwrap().key, key);
    assert!(states.borrow()[&key].group.pose.open);
    let mut finished = [row(Some(Rc::from("first")), Status::Failed)];
    reconcile(&preview, &mut finished, &mut serial, &states);
    assert_eq!(finished[0].tool_group.as_ref().unwrap().key, key);
    assert!(states.borrow()[&key].group.pose.open);
    let mut replaced = [row(Some(Rc::from("second")), Status::Failed)];
    reconcile(&finished, &mut replaced, &mut serial, &states);
    assert_ne!(replaced[0].tool_group.as_ref().unwrap().key, key);
    assert!(states.borrow().is_empty());
}
