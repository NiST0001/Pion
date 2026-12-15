//! Paint a bounded viewport on the existing GPUI foreground, without an extra surface.
use alacritty_terminal::{index::{Column, Point as GridPoint, Side}, term::cell::Flags, vte::ansi::{Color, NamedColor}};
use gpui::*;
use crate::{p6_terminal_state::Size, terminal_grid::ReplayGrid};

const FONT_SIZE: Pixels = px(14.);
pub(super) const LINE_HEIGHT: Pixels = px(19.);
const PAD: Pixels = px(8.);

#[derive(Clone, Copy)]
pub(super) struct Viewport { pub size: Size, origin: Point<Pixels>, width: Pixels }
impl Viewport {
    // Until the PTY acknowledges a resize, hit the grid actually painted.
    pub fn hit(self, at: Point<Pixels>, grid: Size) -> (GridPoint<usize>, Side) {
        let x = (at.x - self.origin.x) / self.width;
        let y = (at.y - self.origin.y) / LINE_HEIGHT;
        let column = (x as usize).min(grid.columns - 1);
        let side = if x < column as f32 + 0.5 { Side::Left } else { Side::Right };
        (GridPoint::new((y as usize).min(grid.rows - 1), Column(column)), side)
    }
}

#[derive(Clone)]
pub(super) struct Cells { font: Font, width: Pixels }
impl Cells {
    pub fn new(window: &mut Window) -> Self {
        let font = font("monospace");
        let ts = window.text_system();
        let id = ts.resolve_font(&font);
        let width = ts.advance(id, FONT_SIZE, 'M').ok().map(|s| s.width).filter(|w| *w > px(0.)).unwrap_or(px(9.));
        Self { font, width }
    }
    pub fn fit(&self, bounds: Bounds<Pixels>) -> Viewport {
        let size = Size::bounded(((bounds.size.width - PAD * 2.) / self.width).floor() as usize,
            ((bounds.size.height - PAD * 2.) / LINE_HEIGHT).floor() as usize);
        Viewport { size, origin: bounds.origin + point(PAD, PAD), width: self.width }
    }
    pub fn caret(&self, bounds: Bounds<Pixels>, p: GridPoint) -> Bounds<Pixels> {
        Bounds::new(bounds.origin + point(PAD + self.width * p.column.0 as f32, PAD + LINE_HEIGHT * p.line.0.max(0) as f32),
            size(self.width, LINE_HEIGHT))
    }
    pub fn paint(&self, bounds: Bounds<Pixels>, grid: ReplayGrid, focused: bool, forced: bool, marked: &str, window: &mut Window, cx: &mut App) {
        for (row, cells) in grid.rows.iter().enumerate() {
            let y = bounds.origin.y + PAD + LINE_HEIGHT * row as f32;
            if y >= bounds.bottom() { break; }
            for (col, cell) in cells.iter().enumerate() {
                let x = bounds.origin.x + PAD + self.width * col as f32;
                if x >= bounds.right() { break; }
                let origin = point(x, y);
                let flags = cell.flags;
                if flags.contains(Flags::WIDE_CHAR_SPACER) { continue; }
                let inverse = flags.contains(Flags::INVERSE);
                let (fg, bg) = if inverse { (cell.bg, cell.fg) } else { (cell.fg, cell.bg) };
                if forced && inverse || !forced && bg != Color::Named(NamedColor::Background) {
                    let width = if flags.contains(Flags::WIDE_CHAR) { self.width * 2. } else { self.width };
                    window.paint_quad(fill(Bounds::new(origin, size(width, LINE_HEIGHT)),
                        if forced { rgb(0xffffff) } else { ink(bg) }));
                }
                if flags.intersects(Flags::LEADING_WIDE_CHAR_SPACER | Flags::HIDDEN) { continue; }
                if cell.c == ' ' && cell.zerowidth().is_none() && !flags.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT) { continue; }
                let mut text = String::new();
                text.push(cell.c);
                if let Some(suffix) = cell.zerowidth() { text.extend(suffix.iter().copied()); }
                let color = if forced { rgb(if inverse { 0x000000 } else { 0xffffff }) } else { ink(fg) };
                self.line(origin, text, color.into(), flags, window, cx);
            }
        }
        if focused && grid.cursor.line.0 >= 0 && (grid.cursor.line.0 as usize) < grid.rows.len() && grid.cursor.column.0 < grid.columns {
            let caret = self.caret(bounds, grid.cursor);
            window.paint_quad(fill(Bounds::new(caret.origin, size(px(2.), LINE_HEIGHT)), rgb(0xffffff)));
            if !marked.is_empty() {
                // Native IME preedit is display-only; sanitize controls before shaping.
                let text: String = marked.chars().filter(|c| !c.is_control()).take(grid.columns - grid.cursor.column.0).collect();
                if !text.is_empty() {
                    self.line(caret.origin + point(px(2.), px(0.)), text, rgb(0xffffff).into(), Flags::UNDERLINE, window, cx);
                }
            }
        }
    }
    fn line(&self, origin: Point<Pixels>, text: String, color: Hsla, flags: Flags, window: &mut Window, cx: &mut App) {
        let mut font = self.font.clone();
        if flags.contains(Flags::BOLD) { font.weight = FontWeight::BOLD; }
        if flags.contains(Flags::ITALIC) { font.style = FontStyle::Italic; }
        let runs = [TextRun { len: text.len(), font, color, background_color: None,
            underline: flags.intersects(Flags::ALL_UNDERLINES).then_some(UnderlineStyle { color: Some(color), thickness: px(1.), wavy: false }),
            strikethrough: flags.contains(Flags::STRIKEOUT).then_some(StrikethroughStyle { color: Some(color), thickness: px(1.) }) }];
        let line = window.text_system().shape_line(text.into(), FONT_SIZE, &runs, None);
        let _ = line.paint(origin, LINE_HEIGHT, TextAlign::Left, None, window, cx);
    }
}

fn ink(color: Color) -> Rgba {
    const ANSI: [u32; 16] = [0x171a1d,0xe36c75,0xa9ce8f,0xe8c477,0x84aaf5,0xc89bec,0x88d3de,0xd6dde3,
        0x65737e,0xff8491,0xbbeb9e,0xffdb8e,0x9ebeff,0xd9b4ff,0x9aebf3,0xf9fbfc];
    let value = match color {
        Color::Spec(c) => (u32::from(c.r) << 16) | (u32::from(c.g) << 8) | u32::from(c.b),
        Color::Indexed(i @ 0..=15) => ANSI[i as usize],
        Color::Indexed(i @ 16..=231) => {
            let i = u32::from(i) - 16;
            let channel = |v| if v == 0 { 0 } else { 55 + 40 * v };
            (channel(i / 36) << 16) | (channel(i / 6 % 6) << 8) | channel(i % 6)
        }
        Color::Indexed(i) => (8 + (u32::from(i) - 232) * 10) * 0x010101,
        Color::Named(name) => match name {
            NamedColor::Background => 0x101317,
            NamedColor::DimForeground => 0xbbc6cd,
            _ => ANSI.get(name as usize).copied().unwrap_or(0xe8f4f5),
        },
    };
    rgb(value)
}
