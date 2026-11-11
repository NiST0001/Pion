//! Fixed, bounded VT replay. The listener discards every terminal event; this
//! surface owns no PTY, terminal input, shell, URI handler or backend.
//! OSC clipboard events are discarded; explicit user selection-copy stays local.
use alacritty_terminal::{
    event::VoidListener,
    grid::Dimensions,
    index::{Column, Line, Point},
    term::{cell::{Cell, Flags}, Config, Term},
    vte::ansi::{Color, NamedColor, Processor},
};
use gpui::{
    div, point, prelude::*, px, rgb, size, App, Bounds, Context, Element, ElementId,
    FocusHandle, FontWeight, GlobalElementId, HighlightStyle, Hitbox, HitboxBehavior, InspectorElementId,
    MouseButton,
    IntoElement, LayoutId, Pixels, Position, ScrollHandle, SharedString, Style, StyledText, Window,
};
use gpui_base::{Scrollbar, ScrollbarMode, TextSelection, TextSelectionHandle, TextSelectionRegistration, TextSelectionRun};
use crate::theme::{self, NativePalette};

const FIXTURE: &[u8] = include_bytes!("../fixtures/terminal-replay.vt");
const ROWS: usize = 16;
const MAX_FIXTURE_BYTES: usize = 4096;
// Explicit fixed cell pitch; glyphs are clipped to their terminal occupancy.
// Actual font fallback and CJK/emoji alignment require GUI ruler verification.
const CELL_W: f32 = 9.;
const CELL_H: f32 = 21.;

struct ReplaySize { columns: usize, rows: usize }
impl Dimensions for ReplaySize {
    fn total_lines(&self) -> usize { self.rows }
    fn screen_lines(&self) -> usize { self.rows }
    fn columns(&self) -> usize { self.columns }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ReplayGrid { columns: usize, rows: Vec<Vec<Cell>>, cursor: Point }

fn replay(columns: usize, byte_chunks: bool) -> ReplayGrid {
    assert!(matches!(columns, 60 | 80));
    assert!(FIXTURE.len() <= MAX_FIXTURE_BYTES);
    let size = ReplaySize { columns, rows: ROWS };
    let config = Config { scrolling_history: 0, ..Config::default() };
    let mut terminal = Term::new(config, &size, VoidListener);
    let mut processor: Processor = Processor::new();
    if byte_chunks {
        for byte in FIXTURE.chunks(1) { processor.advance(&mut terminal, byte); }
    } else {
        processor.advance(&mut terminal, FIXTURE);
    }
    let grid = terminal.grid();
    let rows = (0..ROWS).map(|row| {
        (0..columns).map(|col| grid[Point::new(Line(row as i32), Column(col))].clone()).collect()
    }).collect();
    ReplayGrid { columns, rows, cursor: grid.cursor.point }
}

const ANSI: [u32; 16] = [
    0x1c2226, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xd7dce2,
    0x626b73, 0xff7b86, 0xb2e48e, 0xffd98c, 0x82c4ff, 0xe39cf5, 0x79dce8, 0xffffff,
];
fn indexed(index: u8) -> u32 {
    match index {
        0..=15 => ANSI[index as usize],
        16..=231 => {
            let n = index - 16;
            let component = |v: u8| -> u32 { if v == 0 { 0 } else { 55 + u32::from(v) * 40 } };
            (component(n / 36) << 16) | (component((n / 6) % 6) << 8) | component(n % 6)
        }
        _ => { let v = 8 + u32::from(index - 232) * 10; (v << 16) | (v << 8) | v }
    }
}
fn color(value: Color, fallback: u32) -> u32 {
    match value {
        Color::Spec(value) => (u32::from(value.r) << 16) | (u32::from(value.g) << 8) | u32::from(value.b),
        Color::Indexed(value) => indexed(value),
        Color::Named(NamedColor::Foreground | NamedColor::Background) => fallback,
        Color::Named(value) => { let index = value as usize; if index < 16 { ANSI[index] } else { fallback } },
    }
}

struct Glyph {
    text: SharedString,
    styled: StyledText,
    row: usize,
    column: usize,
    width: usize,
    background: u32,
}

fn glyphs(grid: &ReplayGrid, palette: NativePalette) -> Vec<Glyph> {
    let c = palette.colors();
    let mut result = Vec::with_capacity(grid.columns * ROWS);
    for (row, cells) in grid.rows.iter().enumerate() {
        let last = cells.iter().rposition(|cell| !cell.flags.intersects(
            Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER));
        for (column, cell) in cells.iter().enumerate() {
            if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) { continue; }
            let width = if cell.flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
            let mut text = String::new();
            text.push(cell.c);
            if let Some(combining) = cell.zerowidth() { text.extend(combining.iter()); }
            // One logical document contains actual physical screen rows in order.
            if Some(column) == last && row + 1 < ROWS { text.push('\n'); }
            let text: SharedString = text.into();
            let fg = if palette == NativePalette::Contrast { c.text } else { color(cell.fg, c.text) };
            let bg = if palette == NativePalette::Contrast { c.background } else { color(cell.bg, c.background) };
            let mut style = HighlightStyle { color: Some(rgb(fg).into()), ..Default::default() };
            if cell.flags.contains(Flags::BOLD) { style.font_weight = Some(FontWeight::BOLD); }
            let styled = StyledText::new(text.clone()).with_highlights([(0..text.len(), style)]);
            result.push(Glyph { text, styled, row, column, width, background: bg });
        }
    }
    result
}

/// One selectable document: all cell layouts are projected together once per
/// frame. The base SelectableText helper projects one run at a time, so this
/// element uses the same StyledText/selection APIs directly for grid geometry.
struct GridElement { glyphs: Vec<Glyph>, columns: usize, selection: TextSelectionHandle }
impl IntoElement for GridElement { type Element = Self; fn into_element(self) -> Self { self } }
impl Element for GridElement {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;
    fn id(&self) -> Option<ElementId> { Some("terminal-grid".into()) }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut children = Vec::with_capacity(self.glyphs.len());
        for glyph in &mut self.glyphs {
            let (text, ()) = glyph.styled.request_layout(None, None, window, cx);
            // Detached absolute layout children still get measured by GPUI;
            // their final paint positions come from terminal cell coordinates.
            let mut style = Style::default();
            style.position = Position::Absolute;
            style.size.width = px(1000.).into();
            style.size.height = px(CELL_H).into();
            children.push(window.request_layout(style, [text], cx));
        }
        let mut root = Style::default();
        root.size.width = px(self.columns as f32 * CELL_W).into();
        root.size.height = px(ROWS as f32 * CELL_H).into();
        (window.request_layout(root, children, cx), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Hitbox {
        for glyph in &mut self.glyphs {
            let b = glyph_bounds(bounds, glyph);
            glyph.styled.prepaint(None, None, b, &mut (), window, cx);
        }
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let registration = TextSelectionRegistration::new(hitbox.clone(), bounds)
            .with_text_bounds(vec![bounds]).with_rendered_element(&self.selection, window, cx);
        self.selection.register(registration, window, cx);
        hitbox
    }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), _: &mut Hitbox, window: &mut Window, cx: &mut App) {
        let runs: Vec<_> = self.glyphs.iter().enumerate().map(|(i, glyph)| {
            TextSelectionRun::new(glyph.text.clone(), glyph.styled.layout().clone(), glyph_bounds(bounds, glyph)).with_document_order(i as u64)
        }).collect();
        let before = TextSelection::selected_text(window, cx);
        let projection = self.selection.update_runs(&runs, cx);
        if before != TextSelection::selected_text(window, cx) { window.refresh(); }
        let selected = gpui_base::Theme::global(cx).tokens.colors.selection;
        for (glyph, range) in self.glyphs.iter_mut().zip(projection.ranges()) {
            let b = glyph_bounds(bounds, glyph);
            window.paint_quad(gpui::fill(b, rgb(glyph.background)));
            if range.is_some() { window.paint_quad(gpui::fill(b, selected)); }
            window.with_content_mask(Some(gpui::ContentMask { bounds: b }), |window| {
                glyph.styled.paint(None, None, b, &mut (), &mut (), window, cx);
            });
        }
    }
}
fn glyph_bounds(bounds: Bounds<Pixels>, glyph: &Glyph) -> Bounds<Pixels> {
    Bounds::new(point(bounds.left() + px(glyph.column as f32 * CELL_W), bounds.top() + px(glyph.row as f32 * CELL_H)),
        size(px(glyph.width as f32 * CELL_W), px(CELL_H)))
}

pub struct TerminalLab {
    palette: NativePalette,
    active: bool,
    columns: usize,
    byte_chunks: bool,
    grid: ReplayGrid,
    selection: TextSelectionHandle,
    focus: FocusHandle,
    scroll: ScrollHandle,
}
impl TerminalLab {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { palette: NativePalette::default(), active: false, columns: 80, byte_chunks: false,
            grid: replay(80, false), selection: TextSelectionHandle::new("", cx), focus: cx.focus_handle(), scroll: ScrollHandle::new() }
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        if self.palette != palette { self.palette = palette; cx.notify(); }
    }
    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active != active { self.active = active; cx.notify(); }
    }
    fn refresh_replay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        TextSelection::clear(window, cx);
        self.grid = replay(self.columns, self.byte_chunks);
        cx.notify();
    }
}
impl Render for TerminalLab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let columns = self.columns;
        let mode = self.byte_chunks;
        div().id("terminal-lab").track_focus(&self.focus)
            .size_full().min_h_0().flex().flex_col().bg(rgb(c.background)).text_color(rgb(c.text))
            .on_action(cx.listener(|_, _: &gpui_base::input::Copy, window, cx| {
                if !crate::selection::copy_selected(window, cx) { cx.propagate(); }
            }))
            .child(div().px_4().py_2().text_size(px(12.)).text_color(rgb(c.muted))
                .child("本地 VT 固定样本 · 无 PTY / shell / 输入 · OSC 事件丢弃"))
            .child(div().px_4().pb_2().flex().flex_wrap().gap_2()
                .child(theme::button("terminal-columns", format!("{} 列 · 切换", columns), self.palette)
                    .on_click(cx.listener(|this, _, window, cx| { this.columns = if this.columns == 80 { 60 } else { 80 }; this.refresh_replay(window, cx); })))
                .child(theme::button("terminal-chunks", if mode { "单字节 · 切换整块" } else { "整块 · 切换单字节" }, self.palette)
                    .on_click(cx.listener(|this, _, window, cx| { this.byte_chunks = !this.byte_chunks; this.refresh_replay(window, cx); }))))
            .child(div().px_4().pb_2().text_size(px(11.)).text_color(rgb(c.muted))
                .child("标尺：核对中文、emoji 与下一列边界；单格 9 px，宽字符占两格，超出裁剪。"))
            .child(div().relative().flex_1().min_h_0()
                .child(div().id("terminal-scroll").size_full().min_h_0().overflow_scroll().track_scroll(&self.scroll).p_4()
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.focus.focus(window, cx)))
                    .child(div().w(px(columns as f32 * CELL_W)).h(px(ROWS as f32 * CELL_H))
                        .font_family("monospace").text_size(px(14.)).line_height(px(CELL_H))
                        .child(GridElement { glyphs: glyphs(&self.grid, self.palette), columns, selection: self.selection.clone() })))
                .child(Scrollbar::vertical(&self.scroll).id("terminal-vertical").mode(ScrollbarMode::Always))
                .child(Scrollbar::horizontal(&self.scroll).id("terminal-horizontal").mode(ScrollbarMode::Always)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn byte_and_block_replays_match_for_both_geometries() {
        for columns in [60, 80] { assert_eq!(replay(columns, false), replay(columns, true)); }
    }
    #[test]
    fn replay_retains_vt_cells_styles_and_wide_spacers() {
        let result = replay(80, false);
        let cells = &result.rows;
        assert_eq!(cells[1][0].fg, Color::Named(NamedColor::Cyan));
        assert!(cells[1][0].flags.contains(Flags::BOLD));
        assert_eq!(cells[2][0].c, 'P');
        let progress: String = cells[2].iter().map(|c| c.c).collect();
        assert!(progress.starts_with("Progress: done "));
        let unicode = &cells[4];
        let chinese = unicode.iter().position(|c| c.c == '中').unwrap();
        assert!(unicode[chinese].flags.contains(Flags::WIDE_CHAR));
        assert!(unicode[chinese + 1].flags.contains(Flags::WIDE_CHAR_SPACER));
        let combining = unicode.iter().find(|c| c.c == 'e' && c.zerowidth().is_some()).unwrap();
        assert_eq!(combining.zerowidth(), Some(&['\u{301}'][..]));
    }
    #[test]
    fn projected_cells_keep_combining_and_row_boundaries() {
        let grid = replay(80, false);
        let glyphs = glyphs(&grid, NativePalette::default());
        let unicode = glyphs.iter().find(|g| g.text.as_ref() == "中").unwrap();
        assert_eq!(unicode.width, 2);
        assert!(glyphs.iter().any(|g| g.text.as_ref() == "e\u{301}"));
        assert_eq!(glyphs.iter().filter(|g| g.text.ends_with('\n')).count(), ROWS - 1);
        assert_eq!(indexed(208), 0xff8700);
    }
}
