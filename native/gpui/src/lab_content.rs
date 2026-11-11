//! A synthetic, in-memory reading surface. No SDK, configuration or network input.
use std::{ops::Range, sync::Arc, time::Duration};

use gpui::{canvas, div, point, prelude::*, px, rgb, Context, Entity, FocusHandle, HighlightStyle, ImageSource,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollHandle, Subscription,
    TouchDragEvent, TouchPhase, Window};
use gpui_base::{text::CodeBlock, Scrollbar, ScrollbarMode, TextView, TextViewState};
use crate::theme::{self, NativePalette, CARD_RADIUS};

const INTRO: &str = "# 合成内容实验\n\n中文、emoji 👩🏽‍💻、组合字 e\u{301}。跨段选择这些文字。\n\n- 第一项\n- 第二项，包含 **强调** 和 `行内代码`\n\n| 项目 | 状态 |\n| --- | --- |\n| 阅读 | 本地合成 |\n| 选区 | 原生 |\n\n```rust\nfn greeting() {\n    let text = \"你好 🌊\";\n    println!(\"{}\", text);\n}\n```\n";
const OLD: &str = "## 更早的合成页面\n\n这是前插的固定 fixture；阅读位置使用行身份和实际布局补偿。\n\n1. 第一行\n2. 第二行\n3. 第三行\n";
const THINKING: &str = "**思考示例**\n\n合成文本展示可收起的阅读区域；这里没有模型请求。";
const TOOL: &str = "### 合成工具组\n\n- `read` · 示例结果\n- `edit` · 示例差异\n\n```diff\n- old line\n+ new line\n```\n";
const CHUNKS: &[&str] = &[
    "## 逐片追加\n\n这是",
    "本地合成的流式文字，",
    "包含中文与 emoji 🌱。",
    "\n\n- 可暂停\n- 可继续",
    "\n\n选中的既有文字保持在同一实体中。",
    "\n\n```rust\nlet message = \"done\";\n```\n",
];

/// Shared CPU-only fenced-code port. Keep the Arc stable across renders: the
/// mature TextView invalidates its highlight cache by this pipeline identity.
pub(crate) type Highlighter = dyn Fn(&CodeBlock) -> Vec<(Range<usize>, HighlightStyle)> + Send + Sync;

fn keyword_ranges(code: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    // Byte ranges are taken from UTF-8 character boundaries, never character counts.
    let mut start = None;
    for (i, ch) in code.char_indices().chain(std::iter::once((code.len(), ' '))) {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            if start.is_none() { start = Some(i); }
        } else if let Some(from) = start.take() {
            if matches!(&code[from..i], "fn" | "let" | "mut" | "pub" | "struct") {
                spans.push(from..i);
            }
        }
    }
    spans
}

pub(crate) fn keyword_highlighter(color: u32) -> Arc<Highlighter> {
    Arc::new(move |block: &CodeBlock| {
        if block.lang().as_deref() != Some("rust") { return Vec::new(); }
        keyword_ranges(&block.code()).into_iter().map(|range| {
            (range, HighlightStyle { color: Some(rgb(color).into()), ..Default::default() })
        }).collect()
    })
}

struct Row {
    id: &'static str,
    text: Entity<TextViewState>,
    _observer: Subscription,
}

#[derive(Clone, Copy)]
struct Anchor { id: &'static str, relative_y: Pixels }

fn anchored_offset(offset: Pixels, current_y: Pixels, desired_y: Pixels, max: Pixels) -> Pixels {
    (offset - (current_y - desired_y)).max(-max).min(px(0.))
}

pub struct ContentLab {
    palette: NativePalette,
    active: bool,
    auto: bool,
    stream_epoch: u64,
    next_chunk: usize,
    history: bool,
    thinking_open: bool,
    tool_open: bool,
    image_height: f32,
    scroll: ScrollHandle,
    focus: FocusHandle,
    scrollbar_drag: bool,
    touch_drag: bool,
    follow: bool,
    gesture_epoch: u64,
    layout_epoch: u64,
    anchor: Option<Anchor>,
    rows: Vec<Row>,
    highlighter: Arc<Highlighter>,
}

impl ContentLab {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let rows = [
            ("intro", INTRO), ("thinking", THINKING), ("tools", TOOL), ("stream", "")
        ].into_iter().map(|(id, text)| Self::make_row(id, text, cx)).collect();
        Self { palette: NativePalette::default(), active: false, auto: false, stream_epoch: 0,
            next_chunk: 0, history: false, thinking_open: true, tool_open: true,
            image_height: 80., scroll: ScrollHandle::new(), focus: cx.focus_handle(), scrollbar_drag: false,
            touch_drag: false, follow: false, gesture_epoch: 0, layout_epoch: 0, anchor: None, rows,
            highlighter: keyword_highlighter(NativePalette::default().colors().accent) }
    }

    fn make_row(id: &'static str, text: &str, cx: &mut Context<Self>) -> Row {
        let state = cx.new(|cx| TextViewState::markdown(text, cx).selectable(true));
        let observer = cx.observe(&state, |_, _, cx| cx.notify());
        Row { id, text: state, _observer: observer }
    }

    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        if self.palette != palette {
            self.palette = palette;
            self.highlighter = keyword_highlighter(palette.colors().accent);
            cx.notify();
        }
    }

    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active { return; }
        self.active = active;
        self.scrollbar_drag = false;
        self.touch_drag = false;
        self.gesture_epoch = self.gesture_epoch.wrapping_add(1);
        self.layout_epoch = self.layout_epoch.wrapping_add(1);
        self.stream_epoch = self.stream_epoch.wrapping_add(1);
        if active && self.auto { self.schedule_tick(cx); }
        cx.notify();
    }

    fn append(&mut self, cx: &mut Context<Self>) {
        if let Some(chunk) = CHUNKS.get(self.next_chunk) {
            self.next_chunk += 1;
            if let Some(row) = self.rows.iter().find(|row| row.id == "stream") {
                row.text.update(cx, |state, cx| state.push_str(chunk, cx));
            }
            cx.notify();
        } else { self.auto = false; }
    }

    fn schedule_tick(&self, cx: &mut Context<Self>) {
        if !self.active || !self.auto { return; }
        let epoch = self.stream_epoch;
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(Duration::from_millis(700)).await;
            let _ = weak.update(cx, |this, cx| {
                if this.active && this.auto && this.stream_epoch == epoch {
                    this.append(cx);
                    this.schedule_tick(cx);
                }
            });
        }).detach();
    }

    fn visible_ids(&self) -> Vec<&'static str> {
        self.rows.iter().filter(|row| match row.id {
            "thinking" => self.thinking_open, "tools" => self.tool_open, _ => true,
        }).map(|row| row.id).chain(std::iter::once("image")).collect()
    }

    fn measure_anchor(&self, ids: &[&'static str]) -> Option<Anchor> {
        let index = self.scroll.top_item();
        let bounds = self.scroll.bounds_for_item(index)?;
        let id = *ids.get(index)?;
        // GPUI child_bounds are unscrolled layout coordinates; logical_scroll_top
        // applies offset exactly once (also when the top lies in a gap).
        Some(Anchor { id, relative_y: bounds.top() + self.scroll.offset().y - self.scroll.bounds().top() })
    }

    fn at_bottom(&self) -> bool {
        let max = self.scroll.max_offset().y;
        (self.scroll.offset().y + max).abs() <= px(1.)
    }

    fn user_scroll(&mut self, window: &mut Window, cx: &mut Context<Self>, resume_at_bottom: bool) {
        if !self.active { return; }
        self.follow = false;
        self.anchor = None;
        self.gesture_epoch = self.gesture_epoch.wrapping_add(1);
        let epoch = self.gesture_epoch;
        cx.on_next_frame(window, move |this, _, cx| {
            if this.gesture_epoch == epoch {
                this.follow = resume_at_bottom && !this.scrollbar_drag && !this.touch_drag && this.at_bottom();
                this.anchor = this.measure_anchor(&this.visible_ids());
                cx.notify();
            }
        });
    }

    fn key_scroll(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let offset = self.scroll.offset();
        let max = self.scroll.max_offset().y;
        let page = self.scroll.bounds().size.height;
        let y = match key {
            "pageup" => (offset.y + page).min(px(0.)),
            "pagedown" => (offset.y - page).max(-max),
            "home" => px(0.),
            "end" => -max,
            _ => return,
        };
        self.user_scroll(window, cx, true);
        self.scroll.set_offset(point(offset.x, y));
        cx.notify();
    }

    fn after_layout(&mut self, ids: Vec<&'static str>, window: &mut Window, cx: &mut Context<Self>) {
        let old = self.anchor;
        let epoch = self.gesture_epoch;
        self.layout_epoch = self.layout_epoch.wrapping_add(1);
        let layout_epoch = self.layout_epoch;
        cx.on_next_frame(window, move |this, _, cx| {
            if !this.active || this.gesture_epoch != epoch || this.layout_epoch != layout_epoch { return; }
            let mut changed = false;
            if this.follow {
                if !this.at_bottom() {
                    this.scroll.scroll_to_bottom();
                    changed = true;
                }
            } else if let Some(anchor) = old {
                if let Some(index) = ids.iter().position(|id| *id == anchor.id) {
                    if let Some(bounds) = this.scroll.bounds_for_item(index) {
                        let current = bounds.top() + this.scroll.offset().y - this.scroll.bounds().top();
                        let delta = current - anchor.relative_y;
                        if delta.abs() > px(0.1) {
                            let offset = this.scroll.offset();
                            let y = anchored_offset(offset.y, current, anchor.relative_y, this.scroll.max_offset().y);
                            this.scroll.set_offset(point(offset.x, y));
                            changed = true;
                        }
                    }
                }
            }
            this.anchor = this.measure_anchor(&ids);
            if changed { cx.notify(); }
        });
    }
}

impl Render for ContentLab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let ids = self.visible_ids();
        if self.active { self.after_layout(ids, window, cx); }
        let mut viewport = div().id("content-lab-viewport").flex_1().min_h_0().w_full()
            .track_focus(&self.focus)
            .flex().flex_col().overflow_y_scroll().track_scroll(&self.scroll).p_4()
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "pageup" | "pagedown" | "home" | "end") {
                    this.key_scroll(&event.keystroke.key, window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_scroll(cx.listener(|this, _, window, cx| this.user_scroll(window, cx, true)))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                this.focus.focus(window, cx);
                this.user_scroll(window, cx, false);
            }));
        for row in &self.rows {
            if (row.id == "thinking" && !self.thinking_open) || (row.id == "tools" && !self.tool_open) { continue; }
            // Base defaults open links and fetch URI images. Both are explicitly sealed here.
            let text = TextView::new(&row.text)
                .on_link_click(|_, _, _, _| {})
                .image_source(|_| ImageSource::Custom(Arc::new(|_, _| None)))
                .shared_code_block_highlighter(self.highlighter.clone());
            viewport = viewport.child(div().id(row.id).w_full().flex_shrink_0().p_4().mb_3()
                .rounded(px(CARD_RADIUS)).border_1().border_color(rgb(c.border))
                .bg(rgb(c.surface)).child(text));
        }
        viewport = viewport.child(div().id("image").w_full().h(px(self.image_height)).flex_shrink_0().mb_3()
            .rounded(px(CARD_RADIUS)).border_1().border_color(rgb(c.border))
            .flex().items_center().justify_center().text_color(rgb(c.muted))
            .child("本地图片占位 · 无图像读取"));
        div().size_full().flex().flex_col().min_h_0().bg(rgb(c.background)).text_color(rgb(c.text))
            .child(div().px_4().py_2().text_size(px(12.)).text_color(rgb(c.muted))
                .child("合成数据 · 纯内存 · 无 SDK、网络或用户配置"))
            .child(div().px_4().pb_2().flex().flex_wrap().gap_2()
                .child(theme::button("content-next", "下一片", self.palette)
                    .disabled(self.next_chunk >= CHUNKS.len())
                    .on_click(cx.listener(|this, _, _, cx| this.append(cx))))
                .child(theme::button("content-auto", if self.auto { "暂停流式" } else { "自动流式" }, self.palette)
                    .disabled(self.next_chunk >= CHUNKS.len())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.auto = !this.auto; this.stream_epoch = this.stream_epoch.wrapping_add(1);
                        if this.auto { this.schedule_tick(cx); } cx.notify();
                    })))
                .child(theme::button("content-history", "前插旧页", self.palette).disabled(self.history)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.history { this.history = true; this.rows.insert(0, Self::make_row("old", OLD, cx)); cx.notify(); }
                    })))
                .child(theme::button("content-thinking", if self.thinking_open { "收起思考" } else { "展开思考" }, self.palette)
                    .on_click(cx.listener(|this, _, _, cx| { this.thinking_open = !this.thinking_open; cx.notify(); })))
                .child(theme::button("content-tools", if self.tool_open { "收起工具组" } else { "展开工具组" }, self.palette)
                    .on_click(cx.listener(|this, _, _, cx| { this.tool_open = !this.tool_open; cx.notify(); })))
                .child(theme::button("content-image", "增加占位高度", self.palette)
                    .on_click(cx.listener(|this, _, _, cx| { this.image_height = (this.image_height + 80.).min(720.); cx.notify(); })))
                .child(theme::button("content-bottom", "回到底部", self.palette)
                    .on_click(cx.listener(|this, _, _, cx| { this.follow = true; this.anchor = None; this.scroll.scroll_to_bottom(); cx.notify(); }))))
            .child(div().relative().flex().flex_col().flex_1().min_h_0().w_full()
                .child(viewport)
                .child(Scrollbar::vertical(&self.scroll).id("content-scrollbar").mode(ScrollbarMode::Always))
                .child(canvas(|_, _, _| (), {
                    let weak = cx.weak_entity();
                    move |bounds, _, window, _| {
                        let weak_down = weak.clone();
                        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                            if phase.capture() && event.button == MouseButton::Left
                                && bounds.contains(&event.position)
                                && event.position.x >= bounds.right() - Scrollbar::width() {
                                let _ = weak_down.update(cx, |this, cx| {
                                    this.scrollbar_drag = true;
                                    this.user_scroll(window, cx, true);
                                });
                            }
                        });
                        let weak_move = weak.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase.capture() && event.dragging() {
                                let _ = weak_move.update(cx, |this, cx| {
                                    if this.scrollbar_drag { this.user_scroll(window, cx, true); }
                                });
                            }
                        });
                        let weak_up = weak.clone();
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                            if phase.capture() && event.button == MouseButton::Left {
                                let _ = weak_up.update(cx, |this, cx| {
                                    if this.scrollbar_drag {
                                        this.scrollbar_drag = false;
                                        this.user_scroll(window, cx, true);
                                    }
                                });
                            }
                        });
                        window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
                            if phase.capture() && bounds.contains(&event.start_position) {
                                let _ = weak.update(cx, |this, cx| {
                                    this.touch_drag = !matches!(event.phase, TouchPhase::Ended | TouchPhase::Cancelled);
                                    this.user_scroll(window, cx, true);
                                });
                            }
                        });
                    }
                }).absolute().top_0().left_0().size_full()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixture_chunks_preserve_unicode_and_identity() {
        assert!(INTRO.contains("e\u{301}"));
        assert!(INTRO.contains("👩🏽‍💻"));
        let joined = CHUNKS.concat();
        assert!(joined.contains("本地合成的流式文字"));
        assert!(joined.contains("🌱"));
        assert!(!OLD.is_empty());
    }

    #[test]
    fn anchor_compensation_tracks_row_identity_across_layout_changes() {
        // Layout coordinates are unscrolled; index changes when an old page is inserted.
        let anchor = Anchor { id: "tools", relative_y: px(-25.) };
        let old_rows = [("intro", 0.), ("tools", 375.), ("image", 600.)];
        let new_rows = [("old", 0.), ("intro", 120.), ("tools", 495.), ("image", 720.)];
        let old_top = old_rows.iter().find(|(id, _)| *id == anchor.id).unwrap().1;
        let new_top = new_rows.iter().find(|(id, _)| *id == anchor.id).unwrap().1;
        let offset = px(-400.);
        assert_eq!(px(old_top) + offset, anchor.relative_y);
        assert_eq!(anchored_offset(offset, px(new_top) + offset, anchor.relative_y, px(1000.)), px(-520.));
        // Folding an earlier row, image growth or wrapping shifts the same row by
        // measured layout displacement; the offset is clamped to the real range.
        assert_eq!(anchored_offset(px(-520.), px(-105.), px(-25.), px(1000.)), px(-440.));
        assert_eq!(anchored_offset(px(-440.), px(35.), px(-25.), px(1000.)), px(-500.));
        assert_eq!(anchored_offset(px(-10.), px(-100.), px(-25.), px(1000.)), px(0.));
    }

    #[test]
    fn highlights_use_utf8_byte_ranges_and_whole_tokens() {
        let code = "中文 fn x() { let mut value = \"🌱\"; } letter";
        let words: Vec<_> = keyword_ranges(code).into_iter().map(|range| &code[range]).collect();
        assert_eq!(words, ["fn", "let", "mut"]);
    }
}
