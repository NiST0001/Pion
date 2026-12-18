//! Read-only rendering and navigation of the retained local history.
use super::{
    GitPanel,
    history::{Commit, Edge, GraphRow, HistoryKey, HistoryPage, Publication, ROW, RefKind, Target,
        ViewedHistory, reading_row},
    review::review_ink,
};
use crate::{activation::primary_activation, p4_models::panel_style, theme::NativePalette};
use gpui::{App, ClickEvent, Context, Div, ElementId, FontWeight, KeyDownEvent, ListSizingBehavior,
    PathBuilder, Point, Pixels, ScrollStrategy, Stateful, Window, div, point, prelude::*, px, relative, rgb, uniform_list};
use gpui_base::Button;
use pion_ui::animation::ScalarTransition;
use serde_json::{Value, json};
use std::{cell::Cell, rc::Rc};

const MID: f32 = ROW / 2.;
const PITCH: f32 = 14.;
const INSET: f32 = 14.;
const DARK_LANES: [u32; 6] = [0x80c2d0, 0xc6a1e2, 0x91c9a3, 0xe0b279, 0xdf91a1, 0xadaffe];
const LIGHT_LANES: [u32; 6] = [0x216982, 0x734cb0, 0x2b7148, 0x936117, 0xa43d58, 0x5154a0];

#[derive(Clone, Copy)]
struct Frame { now: Option<f64>, enabled: bool, reduced: bool }
impl Default for Frame {
    fn default() -> Self { Self { now: None, enabled: true, reduced: true } }
}
impl Frame {
    fn admit(self, admitted: bool) -> Self { Self { enabled: self.enabled && admitted, ..self } }
}

impl GitPanel {
    pub(super) fn clear_history(&mut self) {
        self.history = ViewedHistory::default();
        self.history_stale = false;
        self.history_notice = None;
        self.history_refs_open = false;
        self.history_scroll.native().set_offset(Default::default());
    }

    pub(super) fn receive_history(&mut self, value: Value, args: &Value, failed: bool) {
        if !self.history_visible() { return; }
        if failed || !self.publish_history(value, args) {
            self.history_stale = self.history.page.is_some();
            self.history_notice = Some("提交图读取失败，可手动刷新。");
        }
    }

    fn publish_history(&mut self, value: Value, args: &Value) -> bool {
        let Some(root) = self.selected_root() else { return false; };
        let Some((page, cursor)) = HistoryPage::parse_reply(value, args, root) else { return false; };
        if self.history_stale && cursor.is_some() { return false; }
        let anchor = self.history.page.as_ref().filter(|_| cursor.is_none()).and_then(|old| {
            let (index, within) = reading_row(f32::from(self.history_scroll.native().offset().y), old.commits.len())?;
            Some((old.commits[index].hash.clone(), within))
        });
        let Some(publication) = self.history.publish(page, cursor.as_ref()) else { return false; };
        self.history_stale = false;
        self.history_notice = None;
        if publication == Publication::Replace {
            if self.history.selected().is_none() {
                let head = self.history.page.as_ref().and_then(|p| p.head.as_deref()).and_then(|h| self.history.index(h));
                self.history.select(head.unwrap_or(0));
            }
            self.history.scroll.0.borrow_mut().deferred_scroll_to_item = None;
            let y = anchor.and_then(|(hash, within)| self.history.index(&hash).map(|i| i as f32 * ROW + within)).unwrap_or(0.);
            self.history_scroll.native().set_offset(point(px(0.), px(-y)));
            self.history.detail_scroll.native().set_offset(Default::default());
            self.history.refs_scroll.native().set_offset(Default::default());
        }
        true
    }

    fn history_visible(&self) -> bool {
        self.state.scope().active && self.dock.is_none_or(|(_, history)| history)
    }

    fn history_interactive(&self) -> bool {
        self.history_visible() && self.confirmation.is_none() && self.switch_proposal.is_none()
    }

    // Kept for the baseline entry; the dock can supply its existing frame clock and input gate.
    pub fn dock_history(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        self.dock_history_frame(Frame::default(), cx)
    }

    pub fn dock_history_with_frame(&self, now: f64, enabled: bool, reduced: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        self.dock_history_frame(Frame { now: Some(now), enabled, reduced }, cx)
    }

    fn dock_history_frame(&self, frame: Frame, cx: &mut Context<Self>) -> Stateful<Div> {
        let forced = self.palette == NativePalette::Contrast;
        div().id("dock-git-history").relative().size_full().min_h_0().min_w_0().overflow_hidden()
            .flex().flex_col().role(gpui::Role::Region).aria_label("提交图")
            .when(forced, |d| d.bg(rgb(self.palette.colors().panel)))
            .when(!forced, |d| d.children(self.review_base.map(|base| base())))
            .child(div().relative().min_h_0().min_w_0().size_full().flex().flex_col().p(px(10.))
                .child(self.history_body(true, frame, cx)))
    }

    pub(super) fn history_rows(&self, dock: bool, cx: &mut Context<Self>) -> Div {
        self.history_body(dock, Frame::default(), cx)
    }

    fn history_body(&self, dock: bool, frame: Frame, cx: &mut Context<Self>) -> Div {
        let c = self.palette.colors();
        let frame = frame.admit(self.history_interactive());
        let page = self.history.page.as_ref();
        let status = self.history_notice
            .or_else(|| self.selected_root().is_none().then_some("选择项目中的会话以查看提交历史。"))
            .or_else(|| self.history_stale.then_some("提交图需刷新 · 已保留当前页"))
            .or_else(|| page.filter(|p| p.commits.is_empty()).map(|_| "此仓库暂无提交"));

        let refresh = self.history_control("git-history-refresh", "刷新本地提交".into(), !self.ready(), frame, cx,
            |this, _, cx| { this.request("history", json!({"cursor":null}), cx); }).child("刷新");
        let heading = match page {
            Some(p) => match (&p.head, &p.current_branch) {
                (Some(_), Some(branch)) => format!("HEAD → {branch}"),
                (Some(head), None) => format!("游离 HEAD · {}", short_hash(head)),
                (None, Some(branch)) => format!("{branch} · HEAD 尚无提交"),
                (None, None) => "HEAD 尚无提交".into(),
            },
            None => "本地可达提交".into(),
        };
        let mut toolbar = div().flex().items_center().gap(px(5.)).h(px(28.)).flex_none()
            .child(div().text_size(px(16.)).text_color(rgb(c.warm)).flex_1().min_w_0().truncate().child(heading))
            .child(ink("history-refresh-ink", refresh, self.palette, frame.admit(self.ready())));
        if let Some(head) = page.and_then(|p| p.head.as_ref()).filter(|h| self.history.index(h).is_some()) {
            let head = head.clone();
            let button = self.history_control("git-history-head", "定位当前 HEAD".into(), false, frame, cx,
                move |this, window, cx| this.history_jump(&head, window, cx)).child("HEAD");
            toolbar = toolbar.child(ink("history-head-ink", button, self.palette, frame));
        }
        let mut body = div().min_w_0().min_h_0().flex().flex_col().gap(px(5.)).text_color(review_ink(self.palette, false))
            .text_size(px(14.)).line_height(px(20.)).when(dock, |d| d.flex_1())
            .child(toolbar).children(status.map(|status|
                div().h(px(18.)).flex_none().truncate().text_color(review_ink(self.palette, true)).child(status)));
        let Some(page) = page.filter(|p| !p.commits.is_empty()) else { return body; };
        let count = page.commits.len();
        let focus = self.history.focus.borrow_mut().get_or_insert_with(|| cx.focus_handle().tab_stop(true)).clone();
        let scroll = self.history.scroll.clone();
        let animate = self.palette != NativePalette::Contrast && !cx.reduce_motion();
        for handle in [&self.history_scroll, &self.history.refs_scroll, &self.history.detail_scroll] {
            handle.set_animation_enabled(animate);
        }
        scroll.0.borrow_mut().base_handle = self.history_scroll.native();
        let entity = cx.entity().downgrade();
        let generation = self.generation;
        let keyboard_focus = focus.clone();
        let commits = uniform_list("git-history-commits", count, move |range, _, cx| {
            entity.update(cx, |this, cx| range.filter_map(|i| this.history_row(i, frame, cx)).collect::<Vec<_>>())
                .unwrap_or_default()
        }).with_sizing_behavior(ListSizingBehavior::Auto).track_scroll(&scroll).size_full();
        let list = div().id("git-history-navigation").min_h_0().min_w_0().overflow_hidden().rounded(px(5.))
            .border_1().border_color(gpui::transparent_black())
            .role(gpui::Role::List).aria_label("本地提交图；上下键、Home、End 浏览，Enter 查看详情")
            .when(frame.enabled, |list| list.track_focus(&focus).focus_visible(move |s| s.border_color(rgb(c.warm)))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    if this.generation != generation || !this.history_interactive() || !keyboard_focus.is_focused(window)
                        || !window.is_window_active() || !window.is_visible() || event.keystroke.modifiers.modified()
                    { return; }
                    let Some(key) = HistoryKey::parse(&event.keystroke.key) else { return; };
                    if matches!(key, HistoryKey::Enter) && event.is_held { return; }
                    let Some(index) = key.target(this.history.selected_index(), count) else { return; };
                    this.history_choose(index, true, window, cx);
                    cx.stop_propagation();
                    window.prevent_default();
                })))
            .when(dock, |l| l.flex_1())
            .when(!dock, |l| l.h(px(ROW * count.min(7) as f32 + 2.)))
            .child(commits).child(self.history_scroll.wheel_listener(false, |_| None));
        body = body.child(list);

        let mut footer = div().flex().items_center().gap(px(6.)).h(px(28.)).flex_none()
            .child(div().flex_1().min_w_0().truncate().text_color(review_ink(self.palette, true))
                .child(format!("已加载 {count} 条{} · 虚线止于视图边界",
                    if self.history.graph.clipped { " · 部分连线省略" } else { "" })));
        if let Some(cursor) = &page.next_cursor {
            let args = json!({"cursor":cursor});
            let disabled = self.history_stale || !self.ready();
            let more = self.history_control("git-history-more", "加载更早的本地提交".into(),
                disabled, frame, cx, move |this, _, cx| {
                    if !this.history_stale { this.request("history", args.clone(), cx); }
                }).child("加载更早");
            footer = footer.child(ink("history-more-ink", more, self.palette, frame.admit(!disabled)));
        } else {
            footer = footer.child(div().text_color(review_ink(self.palette, true)).child("本地历史末尾"));
        }
        body.child(footer).child(self.history_inspector(page, dock, frame, cx))
    }

    fn history_row(&self, index: usize, frame: Frame, cx: &mut Context<Self>) -> Option<Div> {
        let page = self.history.page.as_ref()?;
        let commit = self.history.commit(index)?;
        let mut graph = self.history.graph.rows.get(index)?.clone();
        if self.history_stale { graph.on_branch = false; graph.branch_target = None; }
        let c = self.palette.colors();
        let head = page.head.as_ref() == Some(&commit.hash);
        let selected = self.history.selected_index() == Some(index);
        let hash = commit.hash.clone();
        let mut badges = div().flex().gap(px(4.)).items_center().min_w_0().overflow_hidden().h(px(15.));
        let branch = page.current_branch.as_deref().filter(|_| head && !self.history_stale);
        if head {
            let caption = branch.map_or_else(|| "HEAD".to_owned(), |name| format!("HEAD → {name}"));
            badges = badges.child(badge(caption, rgb(c.warm)).font_weight(FontWeight::BOLD));
        }
        let refs = self.history.refs_at(&hash).filter(|r| r.kind != RefKind::Branch || branch != Some(r.name.as_str()));
        let ref_count = refs.clone().count();
        for r in refs.take(3) {
            let indent = if r.kind == RefKind::Branch { "分支" } else if r.kind == RefKind::Remote { "远程" } else { "标签" };
            badges = badges.child(badge(format!("{indent} {}", r.name), review_ink(self.palette, false)));
        }
        if ref_count > 3 { badges = badges.child(badge(format!("+{}", ref_count - 3), review_ink(self.palette, true))); }
        let label = format!("{}提交 {}：{}{}", if selected { "已选中 · " } else { "" }, &hash,
            subject(commit), if head { " · 当前 HEAD" } else { "" });
        let button = self.history_control(
            ElementId::NamedInteger(format!("history-commit-{hash}").into(), 0), label, false, frame, cx,
            move |this, window, cx| {
                if this.history.index(&hash) == Some(index) { this.history_choose(index, false, window, cx); }
            }).tab_stop(false).focusable(false).aria_selected(selected).h(px(ROW - 2.)).w_full().min_w_0().justify_start()
            .when(selected, |b| b.font_weight(FontWeight::BOLD))
            .child(div().flex().flex_col().min_w_0().w_full().overflow_hidden().gap(px(2.))
                .child(div().truncate().text_size(px(15.)).line_height(px(19.))
                    .when(branch.is_some(), |d| d.text_color(rgb(c.warm)).font_weight(FontWeight::SEMIBOLD))
                    .child(subject(commit).to_owned()))
                .child(div().truncate().text_color(review_ink(self.palette, true)).line_height(px(14.)).child(format!("{} · {} · {}{}",
                    short_hash(&commit.hash), author(commit), &commit.authored_at[..10],
                    if commit.parents.len() > 1 { " · 合并" } else { "" })))
                .when(head || ref_count != 0, |d| d.child(badges)));
        let confirmed = |hash: &str| self.history.index(hash).is_some();
        let canvas = draw_lanes(graph, self.history.graph.last_lane, confirmed, head, self.palette);
        Some(div().flex().items_center().h(px(ROW)).w_full().min_w_0().overflow_hidden()
            .child(canvas).child(div().flex_1().min_w_0().child(ink(
                ElementId::NamedInteger(format!("history-row-ink-{}", commit.hash).into(), 0),
                button, self.palette, frame).selected(selected))))
    }

    fn history_inspector(&self, page: &HistoryPage, dock: bool, frame: Frame, cx: &mut Context<Self>) -> Div {
        let c = self.palette.colors();
        let refs_open = self.history_refs_open;
        let refs_label = format!("分支与标签 · {}", page.refs.len());
        let switch = self.history_control("git-history-ref-toggle", refs_label.clone(), false, frame, cx, |this, _, cx| {
            this.history_refs_open = !this.history_refs_open;
            cx.notify();
        }).aria_expanded(refs_open).child(if refs_open { "返回详情".to_owned() } else { refs_label });
        panel_style::raised(div().min_w_0().min_h_0().flex().flex_col().overflow_hidden()
            .when(dock, |d| d.h(relative(0.34)).max_h(px(192.)).flex_shrink_1())
            .when(!dock, |d| d.h(px(165.))), self.palette, c.panel, 8., cx)
            .child(div().flex().h(px(34.)).flex_none().items_center().px(px(7.)).gap(px(6.))
                .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD)
                    .child(if refs_open { "分支与标签" } else { "提交详情" }))
                .child(ink("history-ref-toggle-ink", switch, self.palette, frame)))
            .child(if refs_open { self.history_refs(page, frame, cx) } else { self.history_detail(frame, cx) })
    }

    fn history_refs(&self, page: &HistoryPage, frame: Frame, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut list = inspector_scroll("git-history-ref-groups", &self.history.refs_scroll);
        for kind in RefKind::ALL {
            let refs = page.refs.iter().filter(|r| r.kind == kind);
            let count = refs.clone().count();
            if count == 0 { continue; }
            list = list.child(div().text_color(review_ink(self.palette, true)).child(format!("{} · {count}", kind.label())));
            for r in refs {
                let current = kind == RefKind::Branch && page.current_branch.as_ref() == Some(&r.name)
                    && page.head.as_ref() == Some(&r.hash);
                let name = format!("{}{} · {}", r.name, if current { " (HEAD)" } else { "" }, short_hash(&r.hash));
                list = list.child(self.history_link(format!("git-ref-{}", r.full_name), name,
                    format!("{} · {}", r.full_name, r.hash), &r.hash, frame, cx));
            }
        }
        if page.refs.is_empty() { list = list.child("没有本地引用。"); }
        list
    }

    fn history_detail(&self, frame: Frame, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = self.palette.colors();
        let mut detail = inspector_scroll("git-history-detail", &self.history.detail_scroll);
        let Some(commit) = self.history.selected() else { return detail.child("选择提交以查看作者、时间和父提交。"); };
        if self.history.page.as_ref().and_then(|p| p.head.as_ref()) == Some(&commit.hash) {
            detail = detail.child(div().text_color(rgb(c.warm)).child("当前 HEAD"));
        }
        detail = detail.child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(subject(commit).to_owned()))
            .child(div().text_color(review_ink(self.palette, true)).child(format!("{} · {}", author(commit), commit.authored_at)))
            .child(hash_text(&commit.hash));
        for r in self.history.refs_at(&commit.hash) {
            detail = detail.child(format!("{} · {}", r.kind.label(), r.name));
        }
        detail = detail.child(div().text_color(review_ink(self.palette, true)).child(format!("父提交 · {}", commit.parents.len())));
        for (i, parent) in commit.parents.iter().enumerate() {
            detail = detail.child(self.history_link(format!("git-parent-{}-{i}", commit.hash),
                format!("父提交 {} · {}", i + 1, short_hash(parent)), format!("父提交 {} · {parent}", i + 1), parent, frame, cx))
                .child(hash_text(parent));
        }
        detail
    }

    fn history_link(&self, id: String, label: String, accessible: String, hash: &str, frame: Frame, cx: &mut Context<Self>) -> impl IntoElement {
        let status = match self.history.target(hash) {
            Target::Loaded(_) => "",
            Target::PendingPage if !self.history_stale => " · 尚未加载",
            Target::PendingPage => " · 待刷新",
            Target::OutsideView => " · 不在本地历史视图",
        };
        let hash = hash.to_owned();
        let button = self.history_control(ElementId::NamedInteger(id.clone().into(), 0), format!("{accessible}{status}"),
            !status.is_empty(), frame, cx, move |this, window, cx| this.history_jump(&hash, window, cx))
            .w_full().min_w_0().justify_start().child(div().w_full().truncate().child(format!("{label}{status}")));
        ink(ElementId::NamedInteger(id.into(), 1), button, self.palette, frame.admit(status.is_empty()))
    }

    fn history_choose(&mut self, index: usize, reveal: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.history.commit(index).is_none() { return; }
        if self.history.select(index) { self.history.detail_scroll.native().set_offset(Default::default()); }
        self.history_refs_open = false;
        if reveal { self.history.scroll.scroll_to_item(index, ScrollStrategy::Nearest); }
        if let Some(focus) = self.history.focus.borrow().as_ref() { focus.focus(window, cx); }
        cx.notify();
    }

    fn history_jump(&mut self, hash: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.history.index(hash) { self.history_choose(index, true, window, cx); }
    }

    fn history_control(&self, id: impl Into<ElementId>, label: String, disabled: bool, frame: Frame, cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> Button {
        let generation = self.generation;
        let disabled = disabled || !frame.enabled || !self.history_interactive();
        let c = self.palette.colors();
        let forced = self.palette == NativePalette::Contrast;
        Button::new(id).disabled(disabled).accessibility_label(label).h(px(26.)).flex_none().px_2().rounded(px(5.))
            .text_size(px(14.)).text_color(review_ink(self.palette, disabled))
            .when(forced, |b| b.border_1().border_color(rgb(c.border)))
            .focus_visible(move |s| s.underline().text_color(rgb(c.warm)))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !disabled && this.generation == generation && this.history_interactive()
                    && window.is_window_active() && window.is_visible() && primary_activation(event)
                { action(this, window, cx); }
            }))
    }
}

fn inspector_scroll(id: &'static str, scroll: &crate::scroll::SmoothScrollHandle) -> Stateful<Div> {
    scroll.vertical_viewport(id, false).flex_1().min_h_0().min_w_0().px(px(8.)).pb(px(6.))
        .flex().flex_col().gap(px(3.))
}
fn subject(commit: &Commit) -> &str { if commit.subject.is_empty() { "（无标题）" } else { &commit.subject } }
fn author(commit: &Commit) -> &str { if commit.author.is_empty() { "作者未知" } else { &commit.author } }
fn short_hash(hash: &str) -> &str { &hash[..8] }
fn hash_text(hash: &str) -> Div {
    div().min_w_0().font_family("monospace").text_size(px(13.))
        .child(hash.as_bytes().chunks(8).map(|chunk| std::str::from_utf8(chunk).unwrap()).collect::<Vec<_>>().join(" "))
}
fn badge(label: impl Into<gpui::SharedString>, color: gpui::Rgba) -> Div {
    let label: gpui::SharedString = label.into();
    div().min_w_0().px_1().text_color(color).text_size(px(13.)).line_height(px(16.)).truncate().child(label)
}

#[derive(Default)]
struct Light { observed: Rc<Cell<bool>>, hovered: bool, curve: ScalarTransition, displayed: f32 }

#[derive(IntoElement)]
struct HistoryInk { id: ElementId, button: Button, palette: NativePalette, frame: Frame, selected: bool }
fn ink(id: impl Into<ElementId>, button: Button, palette: NativePalette, frame: Frame) -> HistoryInk {
    HistoryInk { id: id.into(), button, palette, frame, selected: false }
}
impl HistoryInk {
    fn selected(mut self, selected: bool) -> Self { self.selected = selected; self }
}
impl RenderOnce for HistoryInk {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let base = if self.selected { 0.24 } else { 0. };
        let palette = self.palette;
        let button = self.button.when(self.selected, |b| b.bg(panel_style::highlight(palette, base)));
        if !self.frame.enabled || !window.is_window_active() || !window.is_visible() || cx.has_active_drag() {
            return panel_style::Projected(button);
        }
        let Some(now) = self.frame.now.filter(|_| !self.frame.reduced && !cx.reduce_motion()
            && self.palette != NativePalette::Contrast) else {
            return panel_style::Projected(button.hover(|s| s.underline()));
        };
        let state = window.use_keyed_state(self.id, cx, |_, _| Light::default());
        let (gain, moving, observed) = state.update(cx, |s, _| {
            let over = s.observed.get();
            if over != s.hovered {
                s.curve = ScalarTransition::new(s.displayed);
                s.curve.retarget(now, if over { 1. } else { 0. }, if over { 0.160 } else { 0.085 });
                s.hovered = over;
            }
            s.displayed = s.curve.sample(now);
            (s.displayed, s.curve.active(now), s.observed.clone())
        });
        if moving { window.request_animation_frame(); }
        button.on_hover(move |over, window, _| {
            if observed.replace(*over) != *over { window.refresh(); }
        }).when(gain > 0., |b| panel_style::floating(b, 8., gain, cx)).map(panel_style::Projected)
    }
}

#[derive(Clone, Copy)]
enum PaintEdge { Through(usize, usize), Incoming(usize, usize), Parent(usize, usize, usize) }

fn draw_lanes(row: GraphRow, last_lane: usize, confirmed: impl Fn(&str) -> bool, head: bool, palette: NativePalette) -> impl IntoElement {
    let c = palette.colors();
    let mut boundary = false;
    let paths: Vec<_> = row.edges.iter().filter_map(|e| match e {
        Edge::Through { lane, color, target } if confirmed(target) =>
            Some((PaintEdge::Through(*lane, *color), row.branch_target.as_ref() == Some(target))),
        Edge::Incoming(lane, color) => Some((PaintEdge::Incoming(*lane, *color), row.on_branch && !head)),
        Edge::Parent { from, to, color, target } if confirmed(target) =>
            Some((PaintEdge::Parent(*from, *to, *color), row.on_branch && row.branch_target.as_ref() == Some(target))),
        Edge::Parent { .. } | Edge::Boundary => { boundary = true; None }
        _ => None,
    }).collect();
    let colors = if palette == NativePalette::Contrast { [c.text; 6] }
        else if palette.is_light() { LIGHT_LANES } else { DARK_LANES };
    let paths = Rc::new(paths);
    let lamps = paths.clone();
    let branch = row.on_branch;
    let lane = row.lane;
    gpui::canvas(move |bounds, window, cx| {
        let at = |lane: usize, y: f32| point(bounds.left() + px(INSET + lane as f32 * PITCH), bounds.top() + px(y));
        let center = at(lane, MID);
        if palette != NativePalette::Contrast && let Some(panel_style::PanelLight(emit)) = cx.try_global() {
            let warm = [1., 0.26, 0.04];
            if branch { emit(window, center, None, 9.2, if head { 2.2 } else { 1.25 }, warm); }
            let segment = |a, b| emit(window, a, Some(b), 2.6, 1.05, warm);
            for &(edge, active) in lamps.iter() {
                if !active { continue; }
                match edge {
                    PaintEdge::Through(lane, _) => segment(at(lane, 0.), at(lane, ROW)),
                    PaintEdge::Incoming(lane, _) => segment(at(lane, 0.), at(lane, MID)),
                    PaintEdge::Parent(from, to, _) if from == to => segment(at(from, MID), at(to, ROW)),
                    PaintEdge::Parent(from, to, _) => {
                        let [a,b,c,d] = [at(from, MID), at(from, MID + 16.), at(to, ROW - 16.), at(to, ROW)];
                        let mut last = a;
                        for i in 1..=6 {
                            let t = i as f32 / 6.;
                            let u = 1. - t;
                            let next = a * (u*u*u) + b * (3.*u*u*t) + c * (3.*u*t*t) + d * (t*t*t);
                            segment(last, next);
                            last = next;
                        }
                    }
                }
            }
        }
        center
    }, move |bounds, center, window, _| {
        let at = |lane: usize, y: f32| point(bounds.left() + px(INSET + lane as f32 * PITCH), bounds.top() + px(y));
        let draw = |window: &mut Window, points: &[Point<Pixels>], color, width, alpha| {
            let mut path = PathBuilder::stroke(px(width));
            path.move_to(points[0]);
            if let [_, a, b, end] = points {
                path.cubic_bezier_to(*end, *a, *b);
            } else { path.line_to(points[1]); }
            let mut ink = rgb(color);
            ink.a = alpha;
            if let Ok(path) = path.build() { window.paint_path(path, ink); }
        };
        for &(edge, active) in paths.iter() {
            let stroke = |window: &mut Window, points: &[Point<Pixels>], color| {
                draw(window, points, if active { c.warm } else { colors[color] },
                    if active { 2.6 } else { 1.6 }, 1.);
            };
            match edge {
                PaintEdge::Through(lane, color) => stroke(window, &[at(lane, 0.), at(lane, ROW)], color),
                PaintEdge::Incoming(lane, color) => stroke(window, &[at(lane, 0.), at(lane, MID)], color),
                PaintEdge::Parent(from, to, color) => stroke(window,
                    &[at(from, MID), at(from, MID + 16.), at(to, ROW - 16.), at(to, ROW)], color),
            }
        }
        if boundary {
            for y in [6., 11., 16.] {
                let start = point(center.x + px(3.), center.y + px(y));
                draw(window, &[start, start + point(px(0.), px(2.))], c.muted, 1.35, 1.);
            }
        }
        let mut dot = |radius: f32, ring: bool, color, alpha| {
            let mut path = if ring { PathBuilder::stroke(px(1.35)) } else { PathBuilder::fill() };
            for i in 0..20 {
                let angle = std::f32::consts::TAU * i as f32 / 20.;
                let p = point(center.x + px(radius * angle.cos()), center.y + px(radius * angle.sin()));
                if i == 0 { path.move_to(p); } else { path.line_to(p); }
            }
            path.close();
            let mut ink = rgb(color);
            ink.a = alpha;
            if let Ok(path) = path.build() { window.paint_path(path, ink); }
        };
        if head { dot(7.5, true, c.warm, 1.); }
        dot(if row.on_branch { 4.6 } else { 3.6 }, row.clipped,
            if row.on_branch { c.warm } else { colors[row.color] }, 1.);
    }).w(px(2. * INSET + last_lane as f32 * PITCH)).h(px(ROW)).flex_none()
}
