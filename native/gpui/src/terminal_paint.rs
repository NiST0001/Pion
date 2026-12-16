//! Paint a bounded viewport on the existing GPUI foreground, without an extra surface.
use alacritty_terminal::{grid::Indexed, index::{Column, Line, Point as GridPoint, Side},
    term::cell::Flags, vte::ansi::{Color, CursorShape, NamedColor}};
use gpui::*;
use crate::{p4_models::panel_style::CodeFont, p6_terminal_state::Size, terminal_grid::ReplayGrid,
    theme::{DEEP_BLACK, GRAPHITE, SIGNAL_ORANGE, WHITE}};

const FONT_SIZE: Pixels = px(16.);
pub(super) const LINE_HEIGHT: Pixels = px(23.);
const PAD: Pixels = px(14.);
const PAPER: u32 = 0xf7efe4;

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
    pub fn new(window: &mut Window, cx: &App) -> Self {
        let mut font = font(CodeFont::family(cx));
        font.fallbacks = window.text_style().font_fallbacks;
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
                let selected = grid.selection.is_some_and(|range| {
                    let point = GridPoint::new(Line(row as i32), Column(col));
                    range.contains_cell(&Indexed { point, cell }, grid.cursor, CursorShape::Beam)
                });
                let (color, background) = cell_colors(cell.fg, cell.bg, flags, selected, forced);
                if let Some(background) = background {
                    let width = if flags.contains(Flags::WIDE_CHAR) { self.width * 2. } else { self.width };
                    window.paint_quad(fill(Bounds::new(origin, size(width, LINE_HEIGHT)), background));
                }
                if flags.intersects(Flags::LEADING_WIDE_CHAR_SPACER | Flags::HIDDEN) { continue; }
                if cell.c == ' ' && cell.zerowidth().is_none() && !flags.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT) { continue; }
                let mut text = String::new();
                text.push(cell.c);
                if let Some(suffix) = cell.zerowidth() { text.extend(suffix.iter().copied()); }
                self.line(origin, text, color.into(), flags, window, cx);
            }
        }
        if focused && grid.cursor.line.0 >= 0 && (grid.cursor.line.0 as usize) < grid.rows.len() && grid.cursor.column.0 < grid.columns {
            let caret = self.caret(bounds, grid.cursor);
            let accent = if forced { 0xffffff } else { SIGNAL_ORANGE };
            window.paint_quad(fill(Bounds::new(caret.origin, size(px(2.), LINE_HEIGHT)), rgb(accent)));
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

fn cell_colors(fg: Color, bg: Color, flags: Flags, selected: bool, forced: bool) -> (Rgba, Option<Rgba>) {
    let inverse = flags.contains(Flags::INVERSE);
    if forced {
        return if selected ^ inverse { (rgb(0), Some(rgb(0xffffff))) } else { (rgb(0xffffff), None) };
    }
    if selected {
        return (rgb(WHITE), Some(rgb(GRAPHITE).blend(rgb(SIGNAL_ORANGE).opacity(0.48))));
    }
    let (fg, bg) = if inverse { (bg, fg) } else { (fg, bg) };
    (ink(fg), (bg != Color::Named(NamedColor::Background)).then(|| ink(bg)))
}

fn ink(color: Color) -> Rgba {
    // Oneiron owns the base 16 colours, including the prompt's SGR 93.
    // Applications specifying the xterm cube or true colour keep their RGB.
    const ANSI: [u32; 16] = [
        DEEP_BLACK, 0xff8072, 0xacd496, 0xeec078, 0x8cbaf0, 0xd9a6de, 0x82d2c7, 0xe5dbce,
        0xa39b92, 0xffa193, 0xc7efa9, SIGNAL_ORANGE, 0xb3d9ff, 0xf6c5ea, 0xa9f0de, WHITE,
    ];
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
            NamedColor::Background => DEEP_BLACK,
            NamedColor::DimForeground => 0xbdb4aa,
            NamedColor::BrightForeground => WHITE,
            NamedColor::Cursor => SIGNAL_ORANGE,
            _ => ANSI.get(name as usize).copied().unwrap_or(PAPER),
        },
    };
    rgb(value)
}

#[cfg(test)]
mod tests {
    use super::{Color, Flags, NamedColor, SIGNAL_ORANGE, cell_colors, ink, rgb};

    #[test]
    fn prompt_uses_signal_orange_and_selection_preserves_reverse_video() {
        let accent = Color::Named(NamedColor::BrightYellow);
        assert_eq!(ink(accent), rgb(SIGNAL_ORANGE));
        assert_eq!(ink(Color::Indexed(11)), ink(accent));
        assert_eq!(ink(Color::Indexed(196)), rgb(0xff0000));
        let bg = Color::Named(NamedColor::Background);
        let selected = cell_colors(accent, bg, Flags::empty(), true, false);
        assert_eq!(cell_colors(accent, bg, Flags::INVERSE, true, false), selected);
        assert_eq!(cell_colors(accent, bg, Flags::INVERSE, false, false), (ink(bg), Some(ink(accent))));
        assert_eq!(cell_colors(accent, bg, Flags::empty(), true, true), (rgb(0), Some(rgb(0xffffff))));
    }
}
