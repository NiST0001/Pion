//! Explicit project-only metadata picker. No Portal, filesystem or transport here.
//! A filename is a candidate; Node attachments.prepare remains authoritative.
use gpui::{div, prelude::*, px, rgb, Context, Entity, EntityInputHandler, EventEmitter, Focusable, ScrollHandle, Subscription, Window};
use gpui_base::input::{Input, InputBase, InputEvent, InputState};
use serde_json::Value;
use crate::theme::{self, NativePalette};

#[derive(Clone, Debug)]
pub enum ProjectImageAction { Search(String), Choose { generation: u64, path: String }, Close }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate { pub path: String, pub label: String }
fn safe(s: &str, max: usize) -> bool {
    s.encode_utf16().count() <= max && !s.chars().any(|c| c.is_control()
        || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{fffd}'))
}
pub fn valid_query(query: &str) -> bool { safe(query, 256) }
fn relative(path: &str) -> bool {
    !path.is_empty() && safe(path, 1024) && !path.contains(['\\', ':'])
        && path.split('/').all(|part| !part.is_empty() && !matches!(part, "." | "..") && !part.eq_ignore_ascii_case(".git"))
}
fn image(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg"))
}
/// Only returned, validated project-relative metadata paths reach this join.
/// This lexical gate supplements Node's root/no-follow/header/bytes checks.
pub fn absolute_candidate(cwd: &str, path: &str) -> Option<String> {
    if !cwd.starts_with('/') || !safe(cwd, 4096) || !relative(path) || !image(path)
        || (cwd != "/" && (cwd.ends_with('/') || cwd.split('/').skip(1).any(|p| p.is_empty() || matches!(p, "." | "..")))) { return None; }
    let absolute = format!("{}/{}", cwd.trim_end_matches('/'), path);
    safe(&absolute, 4096).then_some(absolute)
}
pub fn parse_entries(value: &Value, query: &str) -> Option<(Vec<Candidate>, bool)> {
    if value["query"].as_str()? != query { return None; }
    let truncated = value["truncated"].as_bool()?;
    let values = value["entries"].as_array().filter(|v| v.len() <= 40)?;
    let mut seen = std::collections::BTreeSet::new();
    let mut entries = Vec::new();
    for value in values {
        if value.as_object()?.len() != 2 { return None; }
        let path = value["path"].as_str()?; let label = value["label"].as_str()?;
        if !relative(path) || label.is_empty() || !safe(label, 1024) || !seen.insert(path) { return None; }
        if image(path) { entries.push(Candidate { path: path.into(), label: label.into() }); }
    }
    Some((entries, truncated))
}

pub struct ProjectImagePicker {
    input: Entity<InputState>, _input_subscription: Subscription,
    open: bool, pending: bool, generation: u64, entries: Vec<Candidate>,
    highlighted: usize, truncated: bool, status: &'static str, palette: NativePalette,
    edit_revision: u64, loading_revision: u64, scroll: ScrollHandle,
}
impl EventEmitter<ProjectImageAction> for ProjectImagePicker {}
impl ProjectImagePicker {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("文件名或项目相对路径，例如 assets/demo.png"));
        let subscription = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            if !this.open { return; }
            match event {
                InputEvent::Change => {
                    this.edit_revision = this.edit_revision.saturating_add(1);
                    this.entries.clear(); this.status = "请点击搜索或按 Enter；选择列表中的图片后添加。"; cx.notify();
                },
                InputEvent::PressEnter { secondary: false, shift: false } => this.search(window, cx),
                _ => {},
            }
        });
        Self { input, _input_subscription: subscription, open: false, pending: false, generation: 0,
            entries: Vec::new(), highlighted: 0, truncated: false, status: "", palette: NativePalette::default(),
            edit_revision: 0, loading_revision: 0, scroll: ScrollHandle::default() }
    }
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) -> String {
        self.open = true; self.entries.clear();
        window.focus(&self.input.focus_handle(cx), cx); cx.notify();
        self.input.read(cx).value().to_string()
    }
    pub fn close(&mut self, cx: &mut Context<Self>) { self.open = false; self.entries.clear(); cx.notify(); }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub fn loading(&mut self, generation: u64, cx: &mut Context<Self>) {
        self.generation = generation; self.loading_revision = self.edit_revision;
        self.pending = true; self.entries.clear(); self.truncated = false;
        self.status = "正在读取项目文件名…"; cx.notify();
    }
    pub fn finish(&mut self, generation: u64, query: &str, result: Option<(Vec<Candidate>, bool)>, cx: &mut Context<Self>) {
        if !self.open || generation != self.generation { return; }
        self.pending = false;
        // Even an unsubmitted newer edit retires old filename choices.
        if self.edit_revision != self.loading_revision || self.input.read(cx).value().to_string() != query {
            self.entries.clear(); self.status = "查询已变化，请明确搜索。"; cx.notify(); return;
        }
        match result {
            Some((entries, truncated)) => { self.entries = entries; self.truncated = truncated; self.highlighted = 0;
                self.status = if self.entries.is_empty() { "当前结果无 PNG / JPEG；请输入更精确的文件名或项目相对路径。" } else { "请选择图片；类型与文件内容由主进程再次校验。" }; },
            None => { self.entries.clear(); self.status = "项目列表读取失败或不可用；请明确重试。系统选择器仍可单独使用。"; },
        }
        cx.notify();
    }
    fn choose(&mut self, generation: u64, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.pending || generation != self.generation
            || !self.entries.iter().any(|entry| entry.path == path)
            || self.input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()) { return; }
        cx.emit(ProjectImageAction::Choose { generation, path: path.into() });
    }
    fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.pending || self.input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()) { return; }
        let query = self.input.read(cx).value().to_string();
        if !valid_query(&query) { self.status = "查询至多 256 字符，请移除控制字符。"; cx.notify(); return; }
        cx.emit(ProjectImageAction::Search(query));
    }
}
impl Render for ProjectImagePicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open { return div(); }
        let c = self.palette.colors();
        let mut panel = div().w_full().flex().flex_col().gap_2().p_2().border_1().border_color(rgb(c.border))
            .text_size(px(12.)).text_color(rgb(c.text))
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if this.input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()) { return; }
                match event.keystroke.key.as_str() {
                    "escape" => { cx.stop_propagation(); cx.emit(ProjectImageAction::Close); },
                    "up" | "down" if !this.entries.is_empty() => {
                        cx.stop_propagation();
                        let count = this.entries.len();
                        this.highlighted = if event.keystroke.key == "up" { (this.highlighted + count - 1) % count } else { (this.highlighted + 1) % count };
                        this.scroll.scroll_to_item(this.highlighted); cx.notify();
                    },
                    _ => {},
                }
            }))
            .child("项目内附件 · 仅读取当前项目文件名，无系统 Portal。输入路径后搜索并选择结果。")
            .child(InputBase::new("project-image-query").w_full().p_2().border_1().border_color(rgb(c.border))
                .accessibility_label("搜索项目内 PNG 或 JPEG 附件；Enter 搜索，方向键选择，Tab 聚焦添加，Escape 关闭")
                .child(Input::new(&self.input)))
            .child(div().flex().gap_2()
                .child(theme::button("project-image-search", "搜索", self.palette).disabled(self.pending)
                    .on_click(cx.listener(|this, _, window, cx| this.search(window, cx))))
                .child(theme::button("project-image-close", "关闭", self.palette)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ProjectImageAction::Close)))))
            .child(self.status);
        let mut rows = div().id("project-image-results").max_h(px(200.)).overflow_y_scroll()
            .track_scroll(&self.scroll).flex().flex_col().gap_2();
        for (index, candidate) in self.entries.iter().enumerate() {
            let path = candidate.path.clone(); let generation = self.generation;
            rows = rows.child(theme::button(format!("project-image-{index}"), format!("{}{} · {}", if index == self.highlighted { "› " } else { "" }, candidate.label, candidate.path), self.palette)
                .disabled(self.pending).on_click(cx.listener(move |this, _, window, cx| this.choose(generation, &path, window, cx))));
        }
        panel = panel.child(rows);
        if !self.entries.is_empty() {
            let selected = self.entries[self.highlighted].path.clone(); let generation = self.generation;
            panel = panel.child(theme::button("project-image-selected", "添加所选图片", self.palette).disabled(self.pending)
                .on_click(cx.listener(move |this, _, window, cx| this.choose(generation, &selected, window, cx))));
        }
        if self.truncated { panel = panel.child("文件列表已截取；请缩小搜索范围以查找其他图片。"); }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_receipted_project_relative_images_join_exact_cwd() {
        assert_eq!(absolute_candidate("/project", "assets/Picture.JPEG"), Some("/project/assets/Picture.JPEG".into()));
        for path in ["../out.png", "/out.png", "a/../out.png", "a//b.png", "file:///out.png", "a\\b.png", ".git/a.png", "a.svg"] { assert!(absolute_candidate("/project", path).is_none()); }
        for cwd in ["relative", "/project/..", "/project/", "/project//other"] { assert!(absolute_candidate(cwd, "a.png").is_none()); }
    }
    #[test]
    fn lists_validate_all_metadata_and_filter_images_for_display_only() {
        let v = json!({"query":"", "truncated":true,"entries":[{"path":"a.txt","label":"a.txt"},{"path":"img/a.png","label":"a.png"}]});
        let (entries, truncated) = parse_entries(&v, "").unwrap();
        assert!(truncated); assert_eq!(entries.len(), 1); assert_eq!(entries[0].path, "img/a.png");
        assert!(parse_entries(&v, "new").is_none());
        for path in ["../out.png", "file:///out.png", "a/../out.txt"] {
            assert!(parse_entries(&json!({"query":"", "truncated":false,"entries":[{"path":path,"label":"x"}]}), "").is_none());
        }
    }
}
