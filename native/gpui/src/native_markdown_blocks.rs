//! Original MIT project renderer over public mdast/block-plugin/GPUI APIs.
//! Dependency sources are read as API documentation only. No WebView or loader.
use std::{cell::RefCell, collections::{BTreeMap, BTreeSet}, ops::Range, rc::Rc, sync::Arc};
use gpui::{div, prelude::*, px, rgb, AnyElement, App, Entity, FontStyle, FontWeight,
    HighlightStyle, StrikethroughStyle, UnderlineStyle, Window};
use gpui_base::text::{markdown_ast::Node, CodeBlock, MarkdownNode, MarkdownParseContext, MarkdownPlugin};
use crate::{history_pane::HistoryPane, history_projection::{HistoryResourceIntent,
    ResourceReceipt, resource_url}, native_markdown_reveal::{CharacterReveal, MeasuredText},
    theme::{self, NativePalette}};

type Styles = Vec<(Range<usize>, HighlightStyle)>;
#[derive(Clone)]
struct ParsedBlock { node: Node, source: String }
struct Leaf { reveal: Rc<RefCell<CharacterReveal>> }
struct HighlightCache { code: String, language: Option<String>, pipeline: Arc<crate::lab_content::Highlighter>, styles: Styles }
#[derive(Default)]
pub(crate) struct OwnedBlocks {
    leaves: BTreeMap<String, Leaf>, order: Vec<String>,
    highlights: BTreeMap<String, HighlightCache>, now: u64, live: bool, animate: bool,
}
impl OwnedBlocks {
    pub(crate) fn prepare(&mut self, now: u64, live: bool, animate: bool) {
        // Retire only leaves absent from the previous actual projection. Current
        // leaves keep character identities and original deadlines across return.
        let retained: BTreeSet<_> = self.order.iter().cloned().collect();
        self.leaves.retain(|key, _| retained.contains(key));
        self.highlights.retain(|key, _| retained.contains(key));
        self.order.clear(); self.now = now; self.live = live; self.animate = animate;
    }
    pub(crate) fn finish(&mut self) {
        for leaf in self.leaves.values() { leaf.reveal.borrow_mut().finish(); }
    }
    pub(crate) fn advance(&mut self, now: u64, start: u64) -> (bool, bool) {
        let mut running = false;
        for key in &self.order {
            let Some(leaf) = self.leaves.get(key) else { continue; };
            let mut reveal = leaf.reveal.borrow_mut();
            running |= reveal.advance(now, start);
            // Offscreen leaves provide empty receipts from their own prepaint.
            // Only a real visible glyph waiting for paint holds the next leaf.
            if reveal.visible_pending() { return (running, true); }
        }
        (running, false)
    }
    fn leaf(&mut self, key: String, text: String, styles: Styles) -> AnyElement {
        let leaf = self.leaves.entry(key.clone()).or_insert_with(|| Leaf {
            reveal: Rc::new(RefCell::new(CharacterReveal::new(&text, self.live, self.now))) });
        leaf.reveal.borrow_mut().update(&text, self.live, self.now);
        if !self.animate { leaf.reveal.borrow_mut().finish(); }
        self.order.push(key.clone());
        MeasuredText::styled(gpui::ElementId::Name(key.into()), text, leaf.reveal.clone(),
            self.now, self.animate, styles).into_any_element()
    }
    fn render_node(&mut self, node: &Node, key: String, plugin: &OwnedMarkdown,
        window: &mut Window, cx: &mut App) -> AnyElement {
        let colors = plugin.palette.colors();
        match node {
            Node::Root(_) | Node::ListItem(_) | Node::FootnoteDefinition(_) => {
                self.children(node, key, plugin, window, cx)
            }
            Node::List(list) => {
                let mut column = div().flex().flex_col().gap_2().w_full().min_w_0();
                for (index, child) in list.children.iter().enumerate() {
                    let marker = if list.ordered { format!("{}.", list.start.unwrap_or(1) as usize + index) }
                        else { "•".to_owned() };
                    let marker = match child { Node::ListItem(item) => match item.checked {
                        Some(true) => "☑".to_owned(), Some(false) => "☐".to_owned(), None => marker }, _ => marker };
                    column = column.child(div().flex().gap_2().w_full().min_w_0()
                        .child(div().flex_shrink_0().child(marker))
                        .child(div().flex_1().min_w_0().child(self.render_node(child,
                            format!("{key}/{index}"), plugin, window, cx))));
                }
                column.into_any_element()
            }
            Node::Blockquote(_) => div().border_l_2().border_color(rgb(colors.muted)).pl_3()
                .child(self.children(node, key, plugin, window, cx)).into_any_element(),
            Node::Table(table) => {
                let mut rows = div().flex().flex_col().w_full().min_w_0();
                for (ri, row) in table.children.iter().enumerate() {
                    let mut cells = div().flex().w_full().min_w_0().border_b_1().border_color(rgb(colors.border));
                    if let Some(children) = row.children() {
                        for (ci, cell) in children.iter().enumerate() {
                            let align = table.align.get(ci);
                            cells = cells.child(div().flex_1().min_w_0().p_2()
                                .when(ri == 0, |cell| cell.font_weight(FontWeight::BOLD))
                                .when(matches!(align, Some(gpui_base::text::markdown_ast::AlignKind::Center)), |cell| cell.text_center())
                                .when(matches!(align, Some(gpui_base::text::markdown_ast::AlignKind::Right)), |cell| cell.text_right())
                                .child(self.render_node(cell, format!("{key}/{ri}/{ci}"), plugin, window, cx)));
                        }
                    }
                    rows = rows.child(cells);
                }
                rows.into_any_element()
            }
            Node::Code(code) => {
                let valid = self.highlights.get(&key).is_some_and(|cached| cached.code == code.value
                    && cached.language == code.lang && Arc::ptr_eq(&cached.pipeline, &plugin.highlighter));
                if !valid {
                    let block = CodeBlock::from_code(code.value.clone(), code.lang.clone());
                    self.highlights.insert(key.clone(), HighlightCache { code: code.value.clone(),
                        language: code.lang.clone(), pipeline: plugin.highlighter.clone(),
                        styles: (plugin.highlighter)(&block) });
                }
                // Clone pure syntax ranges before safety/reveal projection.
                let styles = self.highlights[&key].styles.clone().into_iter().filter(|(range, _)|
                    range.start <= range.end && range.end <= code.value.len()
                    && code.value.is_char_boundary(range.start) && code.value.is_char_boundary(range.end)).collect();
                div().p_3().rounded(px(6.)).bg(rgb(colors.background)).font_family("monospace")
                    .child(self.leaf(key, code.value.clone(), styles)).into_any_element()
            }
            Node::ThematicBreak(_) => div().w_full().h(px(1.)).bg(rgb(colors.border)).into_any_element(),
            Node::Definition(_) => div().into_any_element(),
            _ => {
                let mut projection = InlineProjection { code_background: Some(rgb(colors.background).into()), ..Default::default() };
                projection.push(node, HighlightStyle::default());
                let mut paragraph = div().w_full().min_w_0()
                    .child(self.leaf(key.clone(), projection.text, projection.styles));
                if let Node::Heading(heading) = node {
                    paragraph = paragraph.font_weight(FontWeight::BOLD)
                        .text_size(px(match heading.depth { 1 => 27., 2 => 23., 3 => 20., _ => 17. }));
                }
                // Resources are explicit keyboard-focusable native actions. Their
                // exact parsed URL and original row receipt flow back to Root.
                for (index, (url, image, label)) in projection.resources.into_iter().enumerate() {
                    if !resource_url(&url) { continue; }
                    let Some(receipt) = plugin.receipt.clone() else { continue; };
                    let pane = plugin.pane.clone();
                    paragraph = paragraph.child(theme::button(gpui::ElementId::Name(format!("{key}/resource/{index}").into()),
                        if image { "预览远程图片" } else { "打开链接" }, plugin.palette)
                        .accessibility_label(label).on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            let intent = if image { HistoryResourceIntent::PreviewImage { receipt: receipt.clone(), url: url.clone() } }
                                else { HistoryResourceIntent::OpenLink { receipt: receipt.clone(), url: url.clone() } };
                            let _ = pane.update(cx, |pane, cx| pane.emit_resource(intent, cx));
                        }));
                }
                paragraph.into_any_element()
            }
        }
    }
    fn children(&mut self, node: &Node, key: String, plugin: &OwnedMarkdown,
        window: &mut Window, cx: &mut App) -> AnyElement {
        let mut column = div().flex().flex_col().gap_2().w_full().min_w_0();
        if let Some(children) = node.children() {
            for (index, child) in children.iter().enumerate() {
                column = column.child(self.render_node(child, format!("{key}/{index}"), plugin, window, cx));
            }
        }
        column.into_any_element()
    }
}

#[derive(Default)]
struct InlineProjection { text: String, styles: Styles, resources: Vec<(String, bool, String)>, code_background: Option<gpui::Hsla> }
impl InlineProjection {
    fn push(&mut self, node: &Node, mut style: HighlightStyle) {
        match node {
            Node::Strong(_) => style.font_weight = Some(FontWeight::BOLD),
            Node::Emphasis(_) => style.font_style = Some(FontStyle::Italic),
            Node::InlineCode(_) => style.background_color = self.code_background,
            Node::Delete(_) => style.strikethrough = Some(StrikethroughStyle { thickness: px(1.), color: None }),
            Node::Link(link) => {
                style.underline = Some(UnderlineStyle { thickness: px(1.), color: None, wavy: false });
                self.resources.push((link.url.clone(), false, node.to_string()));
            }
            Node::Image(image) => {
                let label = format!("[远程图片：{}]", image.alt);
                self.text.push_str(&label); self.resources.push((image.url.clone(), true, label)); return;
            }
            Node::ImageReference(_) => { self.text.push_str("[引用图片 · 保留为文字]"); return; }
            Node::Break(_) => { self.text.push('\n'); return; }
            _ => {}
        }
        if let Some(children) = node.children() {
            for child in children { self.push(child, style); }
        } else {
            let start = self.text.len();
            // HTML/MDX are never interpreted. Only literal AST text reaches the
            // owned StyledText; URI images never enter an image source loader.
            self.text.push_str(&node.to_string());
            if self.text.len() > start { self.styles.push((start..self.text.len(), style)); }
        }
    }
}

pub(crate) struct OwnedMarkdown {
    pub(crate) state: Entity<OwnedBlocks>,
    pub(crate) pane: gpui::WeakEntity<HistoryPane>,
    pub(crate) receipt: Option<ResourceReceipt>,
    pub(crate) palette: NativePalette,
    pub(crate) highlighter: Arc<crate::lab_content::Highlighter>,
}
impl MarkdownPlugin for OwnedMarkdown {
    fn name(&self) -> &str { "pion-owned-mdast-block-v1" }
    fn is_block(&self) -> bool { true }
    fn parse(&self, node: &Node, context: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        Some(MarkdownNode::new(self.name(), ParsedBlock { node: node.clone(),
            source: context.node_source(node).unwrap_or("").to_owned() }).text(node.to_string()))
    }
    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(parsed) = node.data::<ParsedBlock>() else { return div().into_any_element(); };
        // Per-instance framework parse cache supplies immutable data. Clone on
        // every projection before URLs/HTML/reveal are considered.
        let parsed = parsed.clone();
        let key = format!("owned-md/{}", node.source_range().map_or(0, |range| range.start));
        let _original_source = parsed.source;
        self.state.update(cx, |state, cx| state.render_node(&parsed.node, key, self, window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raw_html_is_literal_and_never_creates_resource() {
        let mut projection = InlineProjection::default();
        projection.push(&Node::Html(gpui_base::text::markdown_ast::Html {
            value: "<img src=\"https://example.invalid\" onerror=\"run()\">".into(), position: None }), HighlightStyle::default());
        assert!(projection.text.contains("onerror")); assert!(projection.resources.is_empty());
    }
    #[test]
    fn inline_styles_keep_utf8_ranges_and_original_link_source() {
        use gpui_base::text::markdown_ast::{Link, Strong, Text};
        let node = Node::Link(Link { children: vec![Node::Strong(Strong { children: vec![Node::Text(Text {
            value: "中文🌱".into(), position: None })], position: None })], position: None,
            url: "https://example.invalid/a?q=1".into(), title: None });
        let mut projection = InlineProjection::default(); projection.push(&node, HighlightStyle::default());
        assert_eq!(projection.text, "中文🌱"); assert_eq!(projection.styles[0].0, 0..10);
        assert_eq!(projection.styles[0].1.font_weight, Some(FontWeight::BOLD));
        assert_eq!(projection.resources[0].0, "https://example.invalid/a?q=1");
    }
}
