//! Owned blocks over the maintained parser, with scoped link and code-copy actions.
use super::{FOREGROUND, MUTED, MarkdownActivation, MarkdownLinkAction, MarkdownUrl, tool_group_view::Group};
use super::native_chat_selection::{SelectableLabel, SelectionLeaf, TranscriptSelection};
use super::native_markdown_reveal::{InlineCodeLabel, InlineCodeRanges, Leaf, MeasuredText, PaintReceipts, Reveal, Styles};
use crate::controls::content_glass::{SurfaceLevel, surface};
use gpui::{AnyElement, ClickEvent, Div, FontStyle, FontWeight, HighlightStyle, MouseButton, SharedString,
    StrikethroughStyle, StyledText, UnderlineStyle, div, prelude::*, px, rgb};
use gpui_base::Button;
use crate::p4_models::panel_style::{self, CodeText};
use gpui_base::text::{MarkdownExtensions, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
    editor_host::{BlockNode, parse_markdown}, markdown_ast::Node};
use std::{cell::{Cell, RefCell}, collections::HashMap, ops::Range, rc::Rc, sync::{Arc, LazyLock}};

// Capture every top-level node before the framework's normal resource/link
// renderer sees it. Only our own text and layout elements reach the window.
mod math;

struct Capture;
impl MarkdownPlugin for Capture {
    fn name(&self) -> &str { "pion-glass-owned-block-v1" }
    fn is_block(&self) -> bool { true }
    fn parse(&self, node: &Node, _: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        Some(MarkdownNode::new(self.name(), node.clone()))
    }
}

struct Math;
impl MarkdownPlugin for Math {
    fn name(&self) -> &str { "pion-chat-math" }
    fn parse(&self, node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let Node::InlineMath(_) = node else { return None; };
        math_span(cx.node_source(node)?).map(|_| MarkdownNode::new(self.name(), ()))
    }
}

// Leave currency such as "$5 and $10" alone.
fn math_span(raw: &str) -> Option<&str> {
    if let Some(value) = raw.strip_prefix("$$").and_then(|s| s.strip_suffix("$$")) {
        return Some(value.trim());
    }
    let value = raw.strip_prefix('$')?.strip_suffix('$')?;
    (value.trim() == value).then_some(value)
}

static PIPELINE: LazyLock<Arc<MarkdownExtensions>> =
    LazyLock::new(|| Arc::new(MarkdownExtensions::default().plugin(Math).plugin(Capture)));

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct LeafKey(usize, usize); // source offset, interior slot (table cells)

#[derive(Clone, Copy)]
enum TextKind { Prose, Heading(u8), Code }

enum Block {
    Text(TextKind, LeafKey, Inline),
    Formula(Vec<math::Atom>),
    Quote(Vec<Block>),
    List(Vec<(String, Vec<Block>)>),
    Table(Vec<Vec<Block>>),
    Rule,
}

#[derive(Default)]
struct Inline {
    text: SharedString,
    styles: Styles,
    links: Rc<LinkSpans>,
    code: Option<InlineCodeRanges>,
}

type LinkSpans = Vec<(Range<usize>, MarkdownUrl)>;
struct Definitions<'a> {
    links: HashMap<&'a str, &'a str>,
    source: &'a str,
}
impl<'a> Definitions<'a> {
    fn raw(&self, node: &Node) -> &'a str {
        node.position().and_then(|p| self.source.get(p.start.offset..p.end.offset)).unwrap_or_default()
    }
}

const CODE_ACCENT: u32 = 0xffd99d;
const CODE_RADIUS: f32 = 8.;
// The renderer expands monochrome glyph ink by 1 logical px. Keep a
// further logical pixel for fractional-DPI snapping inside ancestor masks.
const INK_CLEARANCE: f32 = 2.;

fn heading_metrics(level: u8) -> (f32, f32) {
    let size = match level { 1 => 27., 2 => 23., 3 => 21., _ => 19. };
    (size, size + 12.)
}

fn underline() -> UnderlineStyle {
    UnderlineStyle { thickness: px(1.), color: None, wavy: false }
}

fn inline(node: &Node, definitions: &Definitions<'_>) -> Inline {
    fn visit(node: &Node, mut style: HighlightStyle, text: &mut String, styles: &mut Styles,
        links: &mut LinkSpans, code: &mut Vec<Range<usize>>, definitions: &Definitions<'_>, inside_link: bool,
    ) {
        let destination = match node {
            Node::Link(link) => Some(link.url.as_str()),
            Node::LinkReference(link) => definitions.links.get(link.identifier.as_str()).copied(),
            _ => None,
        };
        match node {
            Node::Strong(_) => style.font_weight = Some(FontWeight::BOLD),
            Node::Emphasis(_) => style.font_style = Some(FontStyle::Italic),
            Node::Delete(_) => style.strikethrough = Some(StrikethroughStyle { thickness: px(1.), color: None }),
            Node::InlineCode(_) => {
                style.font_weight = Some(FontWeight::SEMIBOLD);
                style.underline = Some(underline());
            }
            Node::Link(_) | Node::LinkReference(_) => style.underline = Some(underline()),
            _ => {}
        }
        if let Some(children) = node.children() {
            let start = text.len();
            let link = matches!(node, Node::Link(_) | Node::LinkReference(_));
            for child in children { visit(child, style, text, styles, links, code, definitions, inside_link || link); }
            if !inside_link && text[start..].chars().any(|c| !c.is_whitespace())
                && let Some(url) = destination.map(|url| MarkdownUrl(url.into()))
            {
                links.push((start..text.len(), url));
            }
            return;
        }
        let start = text.len();
        match node {
            Node::InlineMath(_) | Node::Math(_) => {
                let raw = definitions.raw(node);
                if let Some(atoms) = math_span(raw).and_then(math::parse) {
                    text.push_str(&math::linear(&atoms));
                } else { text.push_str(raw); }
            }
            Node::Break(_) => text.push('\n'),
            Node::Image(image) => text.push_str(&format!("[图片：{}]", image.alt)),
            Node::ImageReference(image) => text.push_str(&format!("[图片：{}]", image.alt)),
            Node::FootnoteReference(note) => text.push_str(&format!("[^{}]", note.identifier)),
            _ => text.push_str(&node.to_string()), // HTML stays literal.
        }
        if start < text.len() && matches!(node, Node::InlineCode(_)) { code.push(start..text.len()); }
        if start < text.len() && style != HighlightStyle::default() {
            if let Some((range, _)) = styles.last_mut().filter(|(r, s)| r.end == start && *s == style) {
                range.end = text.len();
            } else { styles.push((start..text.len(), style)); }
        }
    }
    let mut text = String::new();
    let mut styles = Vec::new();
    let mut links = Vec::new();
    let mut code = Vec::new();
    visit(node, HighlightStyle::default(), &mut text, &mut styles, &mut links, &mut code, definitions, false);
    Inline { text: text.into(), styles, links: Rc::new(links), code: (!code.is_empty()).then(|| code.into()) }
}

fn fenced(code: &gpui_base::text::markdown_ast::Code) -> Inline {
    // The historical native highlighter is a small Rust keyword pass. Cache
    // ranges with this immutable block; forced colors suppress its accent.
    let text = code.value.clone().into();
    let mut styles = Vec::new();
    if code.lang.as_deref() == Some("rust") {
        let mut start = 0;
        let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
        for (end, ch) in code.value.char_indices().chain([(code.value.len(), ' ')]) {
            if ident(ch) { continue; }
            if matches!(&code.value[start..end], "fn" | "let" | "mut" | "pub" | "impl" | "struct"
                | "enum" | "match" | "use" | "self" | "Self" | "mod" | "trait" | "const" | "async"
                | "await" | "if" | "else" | "return" | "for" | "while" | "in" | "move") {
                styles.push((start..end, HighlightStyle { color: Some(rgb(CODE_ACCENT).into()), ..Default::default() }));
            }
            start = end + ch.len_utf8();
        }
    }
    Inline { text, styles, ..Default::default() }
}

fn blocks(nodes: &[Node], definitions: &Definitions<'_>) -> Vec<Block> {
    nodes.iter().filter_map(|node| block(node, definitions)).collect()
}

fn block(node: &Node, definitions: &Definitions<'_>) -> Option<Block> {
    let key = LeafKey(node.position().map_or(0, |p| p.start.offset), 0);
    Some(match node {
        Node::Math(_) | Node::Paragraph(_) if definitions.raw(node).starts_with("$$")
            && let Some(formula) = math_span(definitions.raw(node)).filter(|s| !s.contains('$')).and_then(math::parse)
            => Block::Formula(formula),
        Node::Heading(heading) => Block::Text(TextKind::Heading(heading.depth), key, inline(node, definitions)),
        Node::Code(code) => Block::Text(TextKind::Code, key, fenced(code)),
        Node::Blockquote(quote) => Block::Quote(blocks(&quote.children, definitions)),
        Node::FootnoteDefinition(note) => Block::Quote(blocks(&note.children, definitions)),
        Node::List(list) => Block::List(list.children.iter().enumerate().filter_map(|(index, child)| {
            let Node::ListItem(item) = child else { return None; };
            let marker = match item.checked {
                Some(true) => "☑".into(), Some(false) => "☐".into(),
                None if list.ordered => format!("{}.", list.start.unwrap_or(1) as usize + index),
                None => "•".into(),
            };
            Some((marker, blocks(&item.children, definitions)))
        }).collect()),
        Node::Table(table) => Block::Table(table.children.iter().filter_map(|row| {
            let Node::TableRow(row) = row else { return None; };
            Some(row.children.iter().map(|cell| Block::Text(TextKind::Prose,
                LeafKey(key.0, cell.position().map_or(0, |p| p.start.offset) + 1), inline(cell, definitions))).collect())
        }).collect()),
        Node::ThematicBreak(_) => Block::Rule,
        Node::Definition(_) => return None,
        _ => Block::Text(TextKind::Prose, key, inline(node, definitions)),
    })
}

// Normalize paired TeX delimiters only in Markdown text, never code or URLs.
fn tex_delimiters(source: &str) -> Option<String> {
    if !source.contains(r"\(") && !source.contains(r"\[") { return None; }
    fn collect(node: &Node, source: &str, marks: &mut Vec<(usize, char)>) {
        if let Node::Text(_) = node && let Some(p) = node.position() {
            // An escape at the beginning of a text node starts its mdast span
            // at the escaped glyph, one byte after the backslash.
            let mut offset = p.start.offset;
            if source[..offset].ends_with('\\') && source[offset..].starts_with(['(', '[', ')', ']']) { offset -= 1; }
            let mut chars = source[offset..p.end.offset].char_indices();
            while let Some((i, c)) = chars.next() {
                if c == '\\' && let Some((_, sign @ ('(' | ')' | '[' | ']'))) = chars.next() {
                    marks.push((offset + i, sign));
                }
            }
        } else if let Some(children) = node.children() {
            for child in children { collect(child, source, marks); }
        }
    }
    let mut marks = Vec::new();
    for entry in parse_markdown(source, PIPELINE.clone()).ok()? {
        if let BlockNode::Custom { node, .. } = entry && let Some(node) = node.data::<Node>() {
            collect(node, source, &mut marks);
        }
    }
    let mut result = String::new();
    let mut start = 0;
    for pair in marks.windows(2) {
        let [(a, open), (b, close)] = pair else { continue; };
        let delimiter = match (open, close) { ('(', ')') => "$", ('[', ']') => "$$", _ => continue };
        let inner = &source[a+2..*b];
        if inner.contains('$') || inner.contains("\n\n") { continue; }
        result.push_str(&source[start..*a]);
        result.push_str(delimiter);
        result.push_str(inner.trim());
        result.push_str(delimiter);
        start = b + 2;
    }
    if start == 0 { return None; }
    result.push_str(&source[start..]);
    Some(result)
}

#[cfg(test)]
fn parse(source: &str) -> Vec<Block> {
    parse_body(source, None)
}

fn parse_body(source: &str, images: Option<&mut super::reply_images::Images>) -> Vec<Block> {
    let normalized = tex_delimiters(source);
    let source = normalized.as_deref().unwrap_or(source);
    let Ok(parsed) = parse_markdown(source, PIPELINE.clone()) else {
        return vec![Block::Text(TextKind::Prose, LeafKey(0, 0), Inline { text: source.to_owned().into(), ..Default::default() })];
    };
    let nodes: Vec<_> = parsed.iter().filter_map(|entry| match entry {
        BlockNode::Custom { node, .. } => node.data::<Node>(),
        _ => None, // capture owns every block from this fixed pipeline
    }).collect();
    fn collect<'a>(node: &'a Node, definitions: &mut Definitions<'a>) {
        if let Node::Definition(def) = node {
            definitions.links.entry(&def.identifier).or_insert(&def.url);
        }
        if let Some(children) = node.children() {
            for child in children { collect(child, definitions); }
        }
    }
    let mut definitions = Definitions { links: HashMap::new(), source };
    for node in &nodes { collect(node, &mut definitions); }
    if let Some(images) = images {
        for node in &nodes { images.collect(node, &definitions.links); }
    }
    nodes.into_iter().filter_map(|node| block(node, &definitions)).collect()
}

// Tool text is literal, including Markdown punctuation, links and line breaks.
// Use the same leaves for layout, reveal, selection and keyword search.
fn body_blocks(source: &str, group: Option<&Group>, images: Option<&mut super::reply_images::Images>) -> Vec<Block> {
    let mut blocks = parse_body(source, images);
    if let Some(group) = group {
        use pion_raytrace_lab::ui_material::{UI_BLUE_SRGB, UI_ORANGE_SRGB};
        let mut line = |slot, label: &str, text: &str, color| {
            let style = HighlightStyle { font_weight: Some(FontWeight::BOLD), color: Some(rgb(color).into()), ..Default::default() };
            // Tool leaves have no Markdown source offset. Reserve two slots per call.
            blocks.push(Block::Text(TextKind::Prose, LeafKey(usize::MAX, slot), Inline {
                text: format!("{label}{text}").into(), styles: vec![(0..label.len(), style)], ..Default::default()
            }));
        };
        for (i, (question, answer)) in group.questions().enumerate() {
            line(2 * i, "问题：", question, UI_ORANGE_SRGB);
            if let Some(answer) = answer { line(2 * i + 1, "回答：", answer, UI_BLUE_SRGB); }
        }
    }
    blocks
}

/// Byte cursors only: an evicted row owns no parsed blocks, styles or text copies.
#[derive(Default)]
pub(super) struct RevealProgress(Vec<(LeafKey, usize)>);

#[derive(Default)]
pub(super) struct OwnedBlocks {
    pub(super) images: super::reply_images::Images,
    source: Option<SharedString>,
    group: Option<Rc<Group>>,
    blocks: Vec<Block>,
    leaves: HashMap<LeafKey, (SharedString, Leaf, SharedString)>,
}

impl OwnedBlocks {
    pub(super) fn progress(&self, now: f64) -> RevealProgress {
        RevealProgress(self.leaves.iter().filter_map(|(&key, (_, state, _))| {
            let end = state.borrow().revealed_end(now);
            (end > 0).then_some((key, end))
        }).collect())
    }

    pub(super) fn resume(&self, progress: RevealProgress) {
        for (key, end) in progress.0 {
            self.leaves[&key].1.borrow_mut().finish(end);
        }
    }

    #[cfg(test)]
    pub(super) fn update(&mut self, source: &str) { self.update_body(source, None); }

    pub(super) fn update_body(&mut self, source: &str, group: Option<&Rc<Group>>) {
        if self.source.as_deref() == Some(source) && self.group.as_ref() == group { return; }
        let append = self.source.as_ref().filter(|old| source.starts_with(old.as_ref())).map(|old| old.len());
        let mut previous = std::mem::take(&mut self.leaves);
        self.group = group.cloned();
        self.images = Default::default();
        self.blocks = body_blocks(source, self.group.as_deref(), Some(&mut self.images));
        visit_text(&self.blocks, &mut |key, text| {
            let reveal = match previous.remove(&key) {
                Some((old, state, _)) if old == *text || (append.is_some() && text.starts_with(old.as_ref())) => state,
                // Closing Markdown delimiters can reinterpret bytes that have
                // already been displayed. Let that restyled leaf settle;
                // subsequent appends resume reveal at the new byte boundary.
                _ if append.is_some_and(|len| key.0 < len) => Rc::new(RefCell::new(Reveal::settled(text.len()))),
                _ => Leaf::default(),
            };
            // Stable selection identity follows this exact reveal leaf. Build it
            // with the parsed content, then share its bytes on animated frames.
            let selection_id = format!("markdown-{}-{}-{:p}", key.0, key.1, Rc::as_ptr(&reveal)).into();
            self.leaves.insert(key, (text.clone(), reveal, selection_id));
        });
        self.source = Some(source.to_owned().into());
    }

    pub(super) fn render(&self, forced: bool, animate: bool, live: bool, now: f64, receipts: &PaintReceipts,
        code_copy: bool, open: Option<&MarkdownLinkAction>, selection: Option<&TranscriptSelection>, row: usize,
    ) -> Div {
        self.column(&self.blocks, &Render { forced, code_copy,
            paint: Some(Paint { animate, live, now, receipts, open, selection }), order: Cell::new((row as u64) << 32) })
    }

    /// Same blocks, typography and code toolbar footprint, without reveal or input owners.
    pub(super) fn measure(&self, forced: bool, code_copy: bool) -> Div {
        self.column(&self.blocks, &Render { forced, code_copy, paint: None, order: Cell::new(0) })
    }

    fn column(&self, blocks: &[Block], render: &Render<'_>) -> Div {
        div().min_w_0().flex().flex_col().gap_2().children(blocks.iter().map(|block| self.element(block, render)))
    }

    fn element(&self, block: &Block, render: &Render<'_>) -> AnyElement {
        let rule = rgb(if render.forced { 0xffffff } else { MUTED });
        match block {
            Block::Text(kind, key, inline) => {
                let mut styles = inline.styles.clone();
                let text_ink = rgb(if render.forced { 0xffffff } else { FOREGROUND }).into();
                for (_, style) in &mut styles {
                    if render.forced { style.color = None; }
                    if let Some(underline) = &mut style.underline { underline.color = Some(text_ink); }
                    if let Some(strike) = &mut style.strikethrough { strike.color = Some(text_ink); }
                }
                styles.retain(|(_, style)| *style != HighlightStyle::default());
                let text = inline.text.clone();
                let leaf = if let Some(paint) = &render.paint {
                    let (_, state, selection_id) = &self.leaves[key];
                    let pending = if paint.animate {
                        state.borrow_mut().pending(text.len(), paint.now)
                    } else {
                        state.borrow_mut().finish(text.len());
                        false
                    };
                    let selection = paint.selection.map(|owner| {
                        let order = render.order.get();
                        render.order.set(order + 1);
                        SelectionLeaf::new(owner.clone(), selection_id.clone(), order, render.forced)
                    });
                    let open = paint.open.filter(|_| !inline.links.is_empty());
                    let code = if render.forced { None } else { inline.code.clone() };
                    if pending {
                        let label = MeasuredText::new(text, &styles, state.clone(), paint.receipts.clone(), paint.now, paint.live, selection)
                            .with_inline_code(code);
                        // Keep the element-ID path when links become interactive at settle.
                        if let Some(open) = open {
                            div().id(link_id(&open.scope, &inline.links)).child(label).into_any_element()
                        } else { label.into_any_element() }
                    } else {
                        let label = StyledText::new(text.clone()).with_highlights(styles);
                        let layout = label.layout().clone();
                        let text_len = text.len();
                        let label = if let Some(selection) = selection {
                            SelectableLabel::new(text, label, selection).into_any_element()
                        } else { label.into_any_element() };
                        let label = if let Some(code) = code {
                            InlineCodeLabel::new(label, layout.clone(), text_len, code).into_any_element()
                        } else { label };
                        if let Some(open) = open {
                            link_text(label, layout, inline.links.clone(), open.clone(), paint.selection.cloned()).into_any_element()
                        } else { label }
                    }
                } else {
                    StyledText::new(text).with_highlights(styles).into_any_element()
                };
                // Reserve ink space in layout for both the animated and settled
                // leaf; keep their shared text/selection geometry untouched.
                let body = div().min_w_0().px(px(INK_CLEARANCE)).py(px(INK_CLEARANCE)).child(leaf);
                // GPUI wraps prose at word boundaries and falls back to glyph
                // boundaries for long tokens. Bound any residual ink (e.g. a
                // single glyph wider than a very narrow table cell).
                let prose = |body: Div| body.whitespace_normal().overflow_x_hidden();
                match kind {
                    TextKind::Prose => prose(body),
                    TextKind::Heading(level) => {
                        let (size, height) = heading_metrics(*level);
                        prose(body).font_weight(FontWeight::BOLD).text_size(px(size)).line_height(px(height))
                    },
                    TextKind::Code => div().relative().min_w_0().flex().flex_col().rounded(px(6.)).p_2()
                        .when(render.forced, |d| d.border_1().border_color(rule))
                        .when(render.paint.is_some() && !render.forced, |d| d.child(surface(SurfaceLevel::Raised, CODE_RADIUS)))
                        .when(render.code_copy, |d| {
                            let button = render.paint.as_ref().and_then(|paint| paint.open.map(|open| {
                                code_copy_button(inline, open.clone(), render.forced, paint.selection.cloned())
                            }));
                            // History reads temporarily retire actions. Keep the same
                            // toolbar footprint during measurement and every paint.
                            d.child(div().flex().justify_end().h(px(COPY_HEIGHT)).flex_shrink_0().mb_1().children(button))
                        })
                        .child(CodeText(body.text_size(px(16.)).line_height(px(24.)))),
                }.into_any_element()
            }
            Block::Quote(children) => self.column(children, render).pl_3()
                .when(render.forced, |d| d.border_l_2().border_color(rule)).into_any_element(),
            Block::List(items) => div().min_w_0().flex().flex_col().gap_1().children(items.iter().map(|(marker, item)| {
                div().flex().min_w_0().gap_2().child(div().flex_none()
                    .px(px(INK_CLEARANCE)).py(px(INK_CLEARANCE)).child(marker.clone()))
                    .child(self.column(item, render).flex_1())
            })).into_any_element(),
            Block::Table(rows) => div().min_w_0().flex().flex_col().overflow_x_hidden().children(rows.iter().enumerate().map(|(i, cells)| {
                div().flex().min_w_0().when(i == 0, |d| d.font_weight(FontWeight::BOLD)
                    .when(render.forced && rows.len() > 1, |header| header.border_b_1().border_color(rule)))
                    .children(cells.iter().map(|cell| {
                        div().min_w_0().flex_1().p_1().child(self.element(cell, render))
                    }))
            })).into_any_element(),
            Block::Formula(atoms) => div().min_w_0().flex().justify_center().py_2()
                .child(math::layout(atoms, 21., if render.forced { 0xffffff } else { FOREGROUND })
                    .flex_wrap().flex_shrink_1().min_w_0().max_w_full()).into_any_element(),
            Block::Rule => div().h(px(1.)).bg(rule).into_any_element(),
        }
    }
}

const COPY_HEIGHT: f32 = 28.;

fn code_copy_style(id: SharedString, forced: bool) -> Button {
    Button::new(id).child("复制代码")
        .px_2().h(px(COPY_HEIGHT)).text_size(px(12.)).line_height(px(18.)).border_0().rounded(px(5.))
        .when(forced, |button| button.border_1().border_color(rgb(0xffffff)))
}

#[derive(IntoElement)]
struct CopyButton(Button, SharedString, bool);
impl gpui::RenderOnce for CopyButton {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl IntoElement {
        use crate::theme::NativePalette;
        let palette = if self.2 { NativePalette::Contrast } else { NativePalette::DivisionDark };
        panel_style::panel_feedback(self.0, self.1.into(), 0, true, false, palette, window, cx)
    }
}

fn code_copy_button(inline: &Inline, action: MarkdownLinkAction, forced: bool,
    selection: Option<TranscriptSelection>,
) -> AnyElement {
    // Bind the native press/release state to this immutable parsed block and scope.
    let identity = inline.links.clone();
    let id: SharedString = format!("markdown-code-copy-{:p}-{:p}", Rc::as_ptr(&action.scope), Rc::as_ptr(&identity)).into();
    // Use the same text as the styled leaf, without fences, trimming, or visual wraps.
    let text = inline.text.clone();
    let button = code_copy_style(id.clone(), forced).accessibility_label("复制代码")
        .focus_visible(|style| style.underline())
        // Use the button's clipped, per-frame hitbox to mask text underneath,
        // while leaving wheel scrolling available. The selection layer clears
        // on capture; suppress only its attempt to start a selection on bubble.
        .block_mouse_except_scroll()
        .on_mouse_down(MouseButton::Left, |_, _, cx| gpui_base::GlobalState::suppress_text_selection(cx))
        .on_click(move |event, window, cx| {
            let _keep_identity = &identity;
            match event {
                ClickEvent::Mouse(click) if click.down.button == MouseButton::Left
                    && click.up.button == MouseButton::Left
                    && !selection.as_ref().is_some_and(|selection| selection.suppress_link(click)) => {},
                ClickEvent::Keyboard(_) => {},
                _ => return,
            }
            if cx.has_active_drag() || !window.is_visible() || !window.is_window_active() { return; }
            cx.stop_propagation();
            (action.activate)(MarkdownActivation::CopyCode(text.clone()), window, cx);
        });
    CopyButton(button, id, forced).into_any_element()
}

fn link_id(scope: &Rc<super::MarkdownLinkScope>, links: &Rc<LinkSpans>) -> SharedString {
    // The Div's original down/up receipt stays with this immutable parse leaf.
    format!("markdown-link-spans-{:p}-{:p}", Rc::as_ptr(scope), Rc::as_ptr(links)).into()
}

fn link_text(label: AnyElement, layout: gpui::TextLayout, links: Rc<LinkSpans>, open: MarkdownLinkAction,
    selection: Option<TranscriptSelection>,
) -> impl IntoElement {
    let id = link_id(&open.scope, &links);
    let click = move |event: &gpui::ClickEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
        let gpui::ClickEvent::Mouse(click) = event else { return; };
        if click.down.button != click.up.button || !matches!(click.up.button, gpui::MouseButton::Left | gpui::MouseButton::Middle)
            || !window.is_visible() || !window.is_window_active() || cx.has_active_drag()
            || selection.as_ref().is_some_and(|selection| selection.suppress_link(click)) { return; }
        let (Ok(down), Ok(up)) = (layout.index_for_position(click.down.position), layout.index_for_position(click.up.position)) else { return; };
        if selection.is_some() && click.up.button == gpui::MouseButton::Left && down != up { return; }
        if let Some((_, url)) = links.iter().find(|(range, _)| range.contains(&down) && range.contains(&up)) {
            (open.activate)(MarkdownActivation::Open(url.clone()), window, cx);
            // Let the window selection layer receive the release for its left press.
            if selection.is_none() || click.up.button != gpui::MouseButton::Left { cx.stop_propagation(); }
        }
    };
    div().id(id).on_click(click.clone()).on_aux_click(click).child(label)
}

struct Render<'a> {
    forced: bool,
    code_copy: bool,
    paint: Option<Paint<'a>>,
    order: Cell<u64>,
}

struct Paint<'a> {
    animate: bool, live: bool, now: f64, receipts: &'a PaintReceipts,
    open: Option<&'a MarkdownLinkAction>,
    selection: Option<&'a TranscriptSelection>,
}

pub(super) fn visit_display_text(source: &str, group: Option<&Group>, mut visit: impl FnMut(&str)) {
    visit_text(&body_blocks(source, group, None), &mut |_, text| visit(text));
}

fn visit_text(blocks: &[Block], visit: &mut impl FnMut(LeafKey, &SharedString)) {
    for block in blocks {
        match block {
            Block::Text(_, key, inline) => visit(*key, &inline.text),
            Block::Quote(children) => visit_text(children, visit),
            Block::List(items) => for (_, children) in items { visit_text(children, visit); },
            Block::Table(rows) => for row in rows { visit_text(row, visit); },
            Block::Rule | Block::Formula(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_keep_outline_clearance_without_inheriting_prose_line_height() {
        for level in 1..=6 {
            let (size, height) = heading_metrics(level);
            assert!(height - size >= 2. * INK_CLEARANCE + 2.);
        }
        assert_eq!(heading_metrics(1).0, 27.);
    }

    #[test]
    fn math_uses_markdown_boundaries_and_leaves_currency_and_code_literal() {
        let blocks = parse(r"中文 $E=mc^2$ 与 \(\alpha_i\)，$5 and $10。

$$\frac{1}{\sqrt{x}}$$

\[
\sum_{i=1}^{n} i
\]

~~~tex
\(a\) $x$ \[b\]
~~~");
        assert!(matches!(&blocks[1], Block::Formula(_)));
        assert!(matches!(&blocks[2], Block::Formula(_)));
        let mut text = vec![];
        visit_text(&blocks, &mut |_, value| text.push(value.to_string()));
        assert_eq!(text, ["中文 E=mc² 与 αᵢ，$5 and $10。", r"\(a\) $x$ \[b\]"]);
        assert!(math::parse(r"\frac{1}").is_none());
        assert!(math::parse(r"\unknown{x}").is_none());
    }

    #[test]
    fn maintained_parser_projects_inert_formats() {
        let blocks = parse("# Title\n\n> 3. **中** and `code`\n\n```rust\nlet x = 1;\n```\n\n[click](javascript:bad) ![alt](https://example.invalid/x)\n\n<img src=x>");
        assert!(matches!(&blocks[0], Block::Text(TextKind::Heading(1), _, _)));
        assert!(matches!(&blocks[1], Block::Quote(children) if matches!(&children[0], Block::List(items) if items[0].0 == "3.")));
        assert!(matches!(&blocks[2], Block::Text(TextKind::Code, _, inline) if inline.styles[0].0 == (0..3)));
        let mut text = vec![];
        visit_text(&blocks, &mut |_, value| text.push(value.to_string()));
        assert_eq!(text, ["Title", "中 and code", "let x = 1;", "click [图片：alt]", "<img src=x>"]);
    }

    #[test]
    fn only_ast_links_get_destinations_and_byte_ranges() {
        let blocks = parse("中 [**猫**](https://example.org/a#b), [ref][id], [bad](https://me@example.org), `https://example.org`, ![alt](https://example.org/preview)\n\n[id]: http://example.org/r");
        let Block::Text(_, _, inline) = &blocks[0] else { panic!("expected prose"); };
        let spans: Vec<_> = inline.links.iter().map(|(range, url)| (&inline.text[range.clone()], url.0.as_ref())).collect();
        assert_eq!(spans, [("猫", "https://example.org/a#b"), ("ref", "http://example.org/r"), ("bad", "https://me@example.org")]);
    }

    #[test]
    fn inline_code_ranges_follow_rendered_utf8_even_inside_links() {
        let blocks = parse("中 [`猫🌱`](https://example.org)  \n`x`\n\n```rust\nlet x = 1;\n```");
        let Block::Text(_, _, inline) = &blocks[0] else { panic!("expected prose"); };
        let code = inline.code.as_deref().unwrap();
        let spans: Vec<_> = code.iter().map(|range| &inline.text[range.clone()]).collect();
        assert_eq!((inline.text.as_ref(), spans), ("中 猫🌱\nx", vec!["猫🌱", "x"]));
        assert_eq!(inline.links[0].0, code[0]);
        assert!(inline.styles.iter().all(|(_, style)| style.background_color.is_none()));
        assert!(matches!(&blocks[1], Block::Text(TextKind::Code, _, fenced) if fenced.code.is_none()));
    }

    #[test]
    fn ask_user_keeps_literal_searchable_lines_in_the_transcript_and_the_drawer() {
        use super::super::{history_rows::content_row, split_backend_activity, tool_group_view::{Call, Detail, Scope, Status}};
        let publish = |status, detail| {
            let call = Call { id: Some("q".into()), name: "oneiron_ask_user".into(), path: None,
                parameters: Some("选择 **平台**？".into()), status, detail, images: None, image_source: None };
            let scope = Scope { epoch: 1, selection: 2, source: None, leaf: None };
            let mut row = content_row("", false);
            row.tool_group = Some(Rc::new(Group::new(scope, vec![call])));
            row.turn_time = Some("10 s".into());
            let mut rows = vec![row];
            let drawer = split_backend_activity(&mut rows, &HashMap::new());
            assert_eq!((rows.len(), drawer.len()), (1, 1));
            assert!(!rows[0].user && rows[0].turn_time.is_some());
            rows.pop().unwrap()
        };
        let waiting = publish(Status::Running, Detail::Summary("进度".into()));
        let mut body = OwnedBlocks::default();
        body.update_body("", waiting.tool_group.as_ref());
        assert_eq!(body.leaves.len(), 1);
        let done = publish(Status::Success, Detail::Summary("Linux\n[原文](https://example.org)".into()));
        assert!(!waiting.same_body(&done));
        body.update_body("", done.tool_group.as_ref());
        assert_eq!(body.leaves.len(), 2);
        assert!(body.blocks.iter().all(|b| matches!(b, Block::Text(_, _, text) if text.links.is_empty())));
        let mut lines = Vec::new();
        visit_display_text("**说明**", done.tool_group.as_deref(), |text| lines.push(text.to_owned()));
        assert_eq!(lines, ["说明", "问题：选择 **平台**？", "回答：Linux\n[原文](https://example.org)"]);
    }

    #[test]
    fn measurement_does_not_borrow_or_finish_reveal() {
        let mut row = OwnedBlocks::default();
        row.update("`中`\n\n```rust\nlet x = 1;\n```");
        let leaf = row.leaves[&LeafKey(0, 0)].1.borrow();
        let _layout = row.measure(false, true);
        drop(leaf);
        assert!(row.leaves[&LeafKey(0, 0)].1.borrow_mut().pending("中".len(), 100.));
    }

    #[test]
    fn evicted_markdown_resumes_only_the_visible_prefix() {
        let mut row = OwnedBlocks::default();
        let source = "**中**🌱\n\nnext";
        row.update(source);
        let key = LeafKey(0, 0);
        row.leaves[&key].1.borrow_mut().finish("中".len());
        let progress = row.progress(1.);
        drop(row);
        let mut fresh = OwnedBlocks::default();
        fresh.update(source);
        fresh.resume(progress);
        assert_eq!(fresh.leaves[&key].1.borrow().revealed_end(2.), "中".len());
        assert!(fresh.leaves.iter().any(|(id, (_, leaf, _))| *id != key && leaf.borrow().revealed_end(2.) == 0));
    }

    #[test]
    fn unchanged_and_appended_body_keep_leaf_state_but_replacement_retires_it() {
        let mut row = OwnedBlocks::default();
        row.update("**中**");
        let key = LeafKey(0, 0);
        let original = row.leaves[&key].1.clone();
        let selection_id = row.leaves[&key].2.clone();
        assert_eq!(selection_id.as_ref(), format!("markdown-0-0-{:p}", Rc::as_ptr(&original)));
        row.update("**中**");
        assert!(Rc::ptr_eq(&original, &row.leaves[&key].1));
        assert_eq!(selection_id.as_ptr(), row.leaves[&key].2.as_ptr());
        row.update("**中**🌱");
        assert!(Rc::ptr_eq(&original, &row.leaves[&key].1));
        row.update("new");
        assert!(!Rc::ptr_eq(&original, &row.leaves[&key].1));
        row.update("");
        assert!(row.leaves.is_empty());
    }
}
