//! Git history paints retained data; only the existing refresh/page buttons request Git.
use super::{GitPanel, Source, history::{Commit, Cursor, Edge, GraphRow, History, HistoryPage, PAGE_BYTES, RefKind, ViewedHistory}};
use crate::{activation::primary_activation, p4_models::panel_style, theme::NativePalette};
use gpui::{ClickEvent, Context, Div, ElementId, PathBuilder, Stateful, div, point, prelude::*, px, rgb};
use gpui_base::Button;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const ROW: f32 = 46.;
const PITCH: f32 = 12.;
const INSET: f32 = 8.;
const DARK_SURFACE_LANES: [u32; 6] = [0x56cfee, 0xc6a1f7, 0x81dca4, 0xf0bb6c, 0xec8b9c, 0x8baeff];
const LIGHT_SURFACE_LANES: [u32; 6] = [0x216982, 0x734cb0, 0x2b7148, 0x936117, 0xa43d58, 0x365f9d];

impl GitPanel {
    pub(super) fn clear_history(&mut self) {
        self.history = ViewedHistory::default();
        self.history_source = None;
        self.history_stale = false;
        self.history_refs_open = false;
        self.history_scroll.set_offset(Default::default());
    }

    pub(super) fn publish_history(&mut self, value: Value, args: &Value, source: Source) -> bool {
        let cursor = match args.get("cursor") {
            Some(Value::Null) => None,
            Some(raw) => match serde_json::from_value::<Cursor>(raw.clone()) {
                Ok(cursor) => Some(cursor),
                Err(_) => return false,
            },
            None => return false,
        };
        if value["page"].to_string().len() > PAGE_BYTES { return false; }
        let Ok(History { page }) = serde_json::from_value(value) else { return false; };
        if !page.valid(&source, cursor.as_ref()) || cursor.as_ref().is_some_and(|cursor| {
            self.history_stale || self.history_source.as_ref() != Some(&source)
                || !self.history.page.as_ref().is_some_and(|previous| page.continues(previous, cursor))
        }) {
            return false;
        }
        if self.status.as_ref().is_some_and(|status| !source.matches_status(status)) { self.clear_review(); }
        self.history.publish(page, cursor.as_ref());
        self.history_source = Some(source);
        self.history_stale = false;
        self.history_scroll.set_offset(Default::default());
        true
    }

    pub fn dock_history(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = self.palette.colors();
        div().id("dock-git-history").size_full().flex().flex_col().gap(px(6.)).p(px(12.))
            .overflow_y_scroll().text_color(rgb(c.text))
            .child(self.button("dock-history-refresh", "刷新本地提交", self.confirmation.is_some() || self.switch_proposal.is_some(), cx, |this, cx| {
                this.request("history", json!({"cursor":null}), cx);
            }).border_0().when(self.palette == NativePalette::Contrast, |b| b.border_1().border_color(rgb(c.border))))
            .when_some(self.notice, |body, notice| body.child(notice))
            .child(self.history_rows(true, cx))
    }

    pub(super) fn history_rows(&self, dock: bool, cx: &mut Context<Self>) -> Div {
        let c = self.palette.colors();
        let high_contrast = self.palette == NativePalette::Contrast;
        let mut body = div().flex().flex_col().gap(px(6.)).min_h_0().min_w_0().text_size(px(12.));
        if dock { body = body.flex_1(); }
        if let Some(request) = self.pending.as_ref().filter(|r| r.params["operation"] == "history") {
            body = body.child(if !self.state.can_dispatch(request) { "等待上一次读取结束…" }
                else if request.params["args"]["cursor"].is_null() { "正在读取提交记录…" }
                else { "正在读取更早提交…" });
        }
        let Some(page) = &self.history.page else {
            return body.child(if self.selected_root().is_some() { "刷新以读取本地提交和引用。" } else { "选择项目以查看提交和分支。" });
        };
        if self.history_stale { body = body.child("仓库快照已变化或读取失败；请刷新。"); }
        let heading = match (&page.head, &page.current_branch) {
            (Some(_), Some(branch)) => format!("当前分支 · {branch}"),
            (Some(head), None) => format!("游离 HEAD · {}", short_hash(head)),
            (None, _) => "HEAD 尚无提交".to_owned(),
        };
        body = body.child(div().truncate().child(heading));
        if page.commits.is_empty() { return body.child("此仓库暂无提交。"); }

        let mut refs_by_hash = BTreeMap::<&str, Vec<_>>::new();
        for reference in &page.refs { refs_by_hash.entry(&reference.hash).or_default().push(reference); }
        let indices: BTreeMap<_, _> = page.commits.iter().enumerate().map(|(i, commit)| (commit.hash.as_str(), i)).collect();
        body = body.child(div().flex().items_center().gap(px(6.)).child(format!("提交 {}–{}", self.history.offset + 1,
            self.history.offset + page.commits.len() as u64))
            .child(self.history_button("git-history-refs", format!("分支与标签 · {} {}", page.refs.len(), if self.history_refs_open { "▾" } else { "▸" }),
                false, cx, |this, cx| { this.history_refs_open = !this.history_refs_open; cx.notify(); })));
        if self.history_refs_open {
            body = body.child(self.history_refs(page, &indices, cx));
        }
        body = body.child(self.history_detail(page));
        if self.history.graph.clipped { body = body.child("提交线过多，部分连线已省略；详情仍显示完整父提交。"); }

        let width = 2. * INSET + self.history.graph.columns.saturating_sub(1) as f32 * PITCH;
        let mut list = div().id("git-history-commits").flex().flex_col().min_h_0().overflow_y_scroll().track_scroll(&self.history_scroll);
        list = if dock { list.flex_1().min_h(px(ROW * 2.)) } else { list.max_h(px(ROW * 8.)) };
        for (commit, graph) in page.commits.iter().zip(&self.history.graph.rows) {
            let head = Some(&commit.hash) == page.head.as_ref();
            let selected = self.history.selected().is_some_and(|selected| selected.hash == commit.hash);
            let refs = refs_by_hash.get(commit.hash.as_str());
            let label = format!("查看提交 {}：{}{}{}", short_hash(&commit.hash), subject(commit),
                if head { "，当前 HEAD" } else { "" }, if commit.parents.len() > 1 { "，合并提交" } else { "" });
            let hash = commit.hash.clone();
            let mut title = div().flex().gap(px(5.)).items_center().min_w_0();
            if head { title = title.child(badge("HEAD", c.accent, high_contrast)); }
            title = title.child(div().min_w_0().truncate().child(subject(commit).to_owned()));
            let mut badges = div().flex().items_center().gap(px(5.)).min_w_0().overflow_hidden();
            if let Some(refs) = refs {
                for reference in refs.iter().take(3) {
                    badges = badges.child(badge(format!("{} · {}", reference.kind.label(), reference.name),
                        ref_color(reference.kind, c.text, c.accent), high_contrast));
                }
                if refs.len() > 3 { badges = badges.child(badge(format!("+{}", refs.len() - 3), c.text, high_contrast)); }
            }
            let row = self.history_control(ElementId::NamedInteger(commit.hash.clone().into(), 0), label, false, cx,
                move |this, cx| { if this.history.select(&hash).is_some() { cx.notify(); } })
                .selected(selected).aria_selected(selected).h(px(ROW)).flex_1().min_w_0().justify_start()
                .styles(|styles| styles.selected(|style| style.bg(panel_style::highlight(self.palette, 0.24))))
                .when(selected && high_contrast, |b| b.font_weight(gpui::FontWeight::BOLD))
                .child(div().flex().flex_col().min_w_0().w_full().overflow_hidden().child(title)
                    .child(div().truncate().child(format!("{} · {} · {}", short_hash(&commit.hash), author(commit), commit.authored_at.get(..16).unwrap_or(&commit.authored_at))))
                    .when(refs.is_some(), |body| body.child(badges)));
            list = list.child(div().flex().flex_none().h(px(ROW)).min_w_0()
                .child(draw_lanes(graph.clone(), width, head, self.palette))
                .child(row));
        }
        body = body.child(list);
        if let Some(cursor) = &page.next_cursor {
            let args = json!({"cursor":cursor});
            body.child(self.button("git-history-more", "加载更早的本地提交",
                self.history_stale || self.confirmation.is_some() || self.switch_proposal.is_some(), cx, move |this, cx| {
                this.request("history", args.clone(), cx);
            }).border_0().when(high_contrast, |b| b.border_1().border_color(rgb(c.border))))
        } else {
            body.child("已到达本地可达历史的末尾。")
        }
    }

    fn history_refs(&self, page: &HistoryPage, indices: &BTreeMap<&str, usize>, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut list = div().id("git-history-ref-groups").flex().flex_col().flex_none().max_h(px(132.)).overflow_y_scroll();
        for kind in RefKind::ALL {
            let refs = page.refs.iter().filter(|r| r.kind == kind);
            list = list.child(format!("{} · {}", kind.label(), refs.clone().count()));
            for reference in refs {
                let loaded = indices.contains_key(reference.hash.as_str());
                let current = kind == RefKind::Branch && page.current_branch.as_ref() == Some(&reference.name)
                    && page.head.as_ref() == Some(&reference.hash);
                let label = format!("{} · {}{}{}", reference.name, short_hash(&reference.hash),
                    if current { " · 当前 HEAD" } else { "" }, if loaded { "" } else { " · 不在当前页" });
                let hash = reference.hash.clone();
                list = list.child(self.history_control(ElementId::NamedInteger(reference.full_name.clone().into(), 1),
                    format!("{} · {}", reference.full_name, label), !loaded, cx, move |this, cx| {
                        if let Some(index) = this.history.select(&hash) {
                            this.history_scroll.scroll_to_item(index);
                            cx.notify();
                        }
                    }).h(px(25.)).flex_none().w_full().min_w_0().justify_start().child(div().truncate().child(label)));
            }
        }
        list
    }

    fn history_detail(&self, page: &HistoryPage) -> Stateful<Div> {
        let selected = self.history.selected();
        let head = selected.is_some_and(|c| page.head.as_ref() == Some(&c.hash));
        let mut detail = div().id("git-history-detail").flex().flex_col().flex_none().min_w_0().max_h(px(110.)).overflow_y_scroll()
            .child(if head { "提交详情 · HEAD" } else { "提交详情" });
        if let Some(commit) = selected {
            detail = detail.child(format!("标题：{}", subject(commit)))
                .child(format!("完整 Hash：{}", commit.hash))
                .child(format!("作者：{}", author(commit)))
                .child(format!("日期：{}", commit.authored_at))
                .child(if commit.parents.is_empty() { "父提交：无".to_owned() } else { format!("父提交：{}", commit.parents.join("\n")) });
        } else { detail = detail.child("选择提交以查看完整信息。"); }
        detail
    }

    fn history_button(&self, id: &'static str, label: String, disabled: bool, cx: &mut Context<Self>, action: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> Button {
        self.history_control(id, label.clone(), disabled, cx, action).child(label)
    }

    fn history_control(&self, id: impl Into<gpui::ElementId>, label: String, disabled: bool, cx: &mut Context<Self>, action: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> Button {
        let generation = self.generation;
        let active = self.state.scope().active && self.dock.is_none_or(|(_, history)| history) && self.confirmation.is_none() && self.switch_proposal.is_none();
        let c = self.palette.colors();
        Button::new(id).disabled(disabled || !active).accessibility_label(label).text_color(rgb(c.text))
            .text_size(px(12.)).px_2().rounded(px(5.)).border_0()
            .when(self.palette == NativePalette::Contrast, |b| b.border_1().border_color(rgb(c.border)))
            .focus_visible(move |style| style.underline().text_color(rgb(c.accent)))
            .styles(|style| style.disabled(|style| style.opacity(0.5)))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !disabled && active && this.generation == generation && window.is_window_active()
                    && primary_activation(event) { action(this, cx); }
            }))
    }
}

fn subject(commit: &Commit) -> &str { if commit.subject.is_empty() { "（无标题）" } else { &commit.subject } }
fn author(commit: &Commit) -> &str { if commit.author.is_empty() { "作者未知" } else { &commit.author } }
fn short_hash(hash: &str) -> &str { &hash[..8] }
fn ref_color(kind: RefKind, text: u32, accent: u32) -> u32 { if kind == RefKind::Branch { accent } else { text } }
fn badge(label: impl Into<gpui::SharedString>, color: u32, high_contrast: bool) -> Div {
    let label: gpui::SharedString = label.into();
    div().min_w_0().px_1().rounded(px(3.)).text_color(rgb(color)).truncate().child(label)
        .when(high_contrast, |d| d.border_1().border_color(rgb(color)))
}

fn draw_lanes(row: GraphRow, width: f32, head: bool, palette: NativePalette) -> impl IntoElement {
    let c = palette.colors();
    let colors = if palette == NativePalette::Contrast { [c.text; 6] }
        else if palette.is_light() { LIGHT_SURFACE_LANES } else { DARK_SURFACE_LANES };
    gpui::canvas(|_, _, _| (), move |bounds, _, window, _| {
        let at = |x: f32, y: f32| point(bounds.left() + px(x), bounds.top() + px(y));
        let x = |lane: usize| INSET + lane as f32 * PITCH;
        let color = |i: usize| rgb(colors[i]);
        for edge in &row.edges {
            let mut path = PathBuilder::stroke(px(1.35));
            let i = match *edge {
                Edge::Through(lane, color) => { path.move_to(at(x(lane), 0.)); path.line_to(at(x(lane), ROW)); color }
                Edge::Incoming(lane, color) => { path.move_to(at(x(lane), 0.)); path.line_to(at(x(lane), ROW / 2.)); color }
                Edge::Parent { from, to, color } => {
                    path.move_to(at(x(from), ROW / 2.));
                    if from != to {
                        path.line_to(at(x(from), ROW / 2. + 4.));
                        path.line_to(at(x(to), ROW - 4.));
                    }
                    path.line_to(at(x(to), ROW));
                    color
                }
            };
            if let Ok(path) = path.build() { window.paint_path(path, color(i)); }
        }
        let mut dot = |radius: f32, ring: bool, color| {
            let mut path = if ring { PathBuilder::stroke(px(1.25)) } else { PathBuilder::fill() };
            for i in 0..=20 {
                let angle = std::f32::consts::TAU * i as f32 / 20.;
                let p = at(x(row.lane) + radius * angle.cos(), ROW / 2. + radius * angle.sin());
                if i == 0 { path.move_to(p); } else { path.line_to(p); }
            }
            path.close();
            if let Ok(path) = path.build() { window.paint_path(path, color); }
        };
        if head { dot(6.4, true, rgb(c.accent)); }
        dot(3.4, false, color(row.color));
    }).w(px(width)).h(px(ROW)).flex_none()
}
