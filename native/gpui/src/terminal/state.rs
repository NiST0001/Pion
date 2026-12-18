//! Pure VT/cache state. No PTY, process, OS clipboard, URI or title dispatch.
use std::{cell::RefCell, rc::Rc};
use alacritty_terminal::{event::{Event, EventListener}, grid::{Dimensions, Scroll}, index::{Column, Line, Point, Side},
    selection::{Selection, SelectionType}, term::{Config, Term, TermMode, viewport_to_point}, vte::ansi::{Handler, Processor}};
use serde::Deserialize;
use crate::terminal_grid::ReplayGrid;

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Metadata {
    pub terminal_id: String, pub cwd: String, pub shell: String, pub sequence: u64, pub exit_code: Option<i32>,
}
impl Metadata {
    pub fn valid(&self) -> bool {
        !self.terminal_id.is_empty()
            && self.terminal_id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') && self.sequence <= crate::agent_wire::SAFE_INTEGER
            && !self.cwd.is_empty()
            && [&self.terminal_id, &self.cwd, &self.shell].iter().all(|v| !v.chars().any(char::is_control))
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Output {
    pub terminal_id: String, pub sequence: u64, pub data: String, pub reset: bool,
    pub exit_code: Option<i32>, #[serde(default)] pub lost_output: bool,
    // Private Node page cursor is passed back unchanged; it never enters a Term.
    pub cursor: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Size { pub columns: usize, pub rows: usize }
impl Size {
    pub fn bounded(columns: usize, rows: usize) -> Self { Self {
        columns: columns.max(alacritty_terminal::term::MIN_COLUMNS),
        rows: rows.max(alacritty_terminal::term::MIN_SCREEN_LINES),
    } }
}
impl Dimensions for Size {
    fn total_lines(&self) -> usize { self.rows }
    fn screen_lines(&self) -> usize { self.rows }
    fn columns(&self) -> usize { self.columns }
}
/// Only bounded, engine-generated DSR/DA replies. OSC, clipboard/color queries,
/// title, bell, permission/exit notifications and arbitrary strings are dropped.
pub(super) fn device_reply(s: &str) -> bool {
    if s == "\x1b[0n" || s == "\x1b[?6c" { return true; }
    if s.len() > 48 { return false; }
    if let Some(body) = s.strip_prefix("\x1b[").and_then(|v| v.strip_suffix('R')) {
        let mut parts = body.split(';');
        return parts.next().is_some_and(number) && parts.next().is_some_and(number) && parts.next().is_none();
    }
    if let Some(body) = s.strip_prefix("\x1b[>0;").and_then(|v| v.strip_suffix(";1c")) { return number(body); }
    false
}
fn number(s: &str) -> bool { !s.is_empty() && s.len() <= 8 && s.bytes().all(|b| b.is_ascii_digit()) }
#[derive(Clone, Default)]
pub(super) struct Listener(Rc<RefCell<Vec<String>>>);
impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(s) = event {
            if device_reply(&s) { let mut pending = self.0.borrow_mut(); if pending.len() < 16 { pending.push(s); } }
        }
    }
}
pub(super) struct Vt {
    pub meta: Metadata, pub term: Term<Listener>, parser: Processor,
    pub size: Size, pub sequence: u64, pub cursor: Option<String>, page_sequence: Option<u64>,
    pub lost: bool, pub closed: bool, pub close_requested: bool, pub epoch: u64, page_replay: bool,
    listener: Listener,
}
impl Vt {
    pub fn new(meta: Metadata, size: Size, epoch: u64) -> Self {
        let listener = Listener::default();
        let config = Config { scrolling_history: 3000, ..Config::default() };
        Self { meta, term: Term::new(config, &size, listener.clone()), parser: Processor::new(), size,
            sequence: 0, cursor: None, page_sequence: None, lost: false, closed: false, close_requested: false, epoch, listener, page_replay: false }
    }
    pub fn resize(&mut self, size: Size) { if self.size != size { self.term.resize(size); self.size = size; } }
    pub fn output(&mut self, output: Output) -> bool {
        if output.terminal_id != self.meta.terminal_id || output.sequence < self.sequence
            || output.sequence > crate::agent_wire::SAFE_INTEGER
            || output.cursor.as_ref().is_some_and(|v| v.is_empty() || !v.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')) { return false; }
        // A private cursor freezes `after` until the final page. All chunks of
        // that immutable replay share one true source sequence.
        if self.cursor.is_some() {
            if output.reset || self.page_sequence != Some(output.sequence) || output.cursor == self.cursor { return false; }
        } else if output.sequence == self.sequence && (!output.data.is_empty() || output.reset) && self.sequence != 0 { return false; }
        let replayed = if self.cursor.is_some() { self.page_replay } else { output.reset };
        self.page_replay = replayed;
        if output.reset {
            self.term.reset_state();
            self.parser = Processor::new();
        }
        self.lost |= output.lost_output;
        self.parser.advance(&mut self.term, output.data.as_bytes());
        // Suppress only historical replay replies. Normal incremental pages
        // retain their narrowly filtered DSR/DA events across every cursor page.
        if replayed { self.listener.0.borrow_mut().clear(); }
        self.cursor = output.cursor;
        if self.cursor.is_none() { self.sequence = output.sequence; self.page_sequence = None; self.page_replay = false; }
        else { self.page_sequence = Some(output.sequence); }
        if output.exit_code.is_some() { self.meta.exit_code = output.exit_code; }
        true
    }
    pub fn replies(&mut self) -> Vec<String> { self.listener.0.borrow_mut().drain(..).collect() }
    pub fn app_cursor(&self) -> bool { self.term.mode().contains(TermMode::APP_CURSOR) }
    pub fn paste(&self, text: &str) -> Option<String> {
        // Remove protocol delimiters and C0 controls other than newline/tab.
        let text: String = text.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t')).collect();
        Some(if self.term.mode().contains(TermMode::BRACKETED_PASTE) { format!("\x1b[200~{text}\x1b[201~") } else { text })
    }
    pub fn follow_input(&mut self) {
        self.term.selection = None;
        self.term.scroll_display(Scroll::Bottom);
    }
    pub fn scroll_range(&self) -> (f32, f32) {
        (self.term.grid().display_offset() as f32, self.term.grid().history_size() as f32)
    }
    pub fn scroll(&mut self, lines: i32) { self.term.scroll_display(Scroll::Delta(lines)); }
    pub fn select(&mut self, (point, side): (Point<usize>, Side), clicks: Option<usize>) {
        let point = viewport_to_point(self.term.grid().display_offset(), point);
        if let Some(count) = clicks {
            let kind = match count { 2 => SelectionType::Semantic, 3.. => SelectionType::Lines, _ => SelectionType::Simple };
            self.term.selection = Some(Selection::new(kind, point, side));
        } else if let Some(selection) = &mut self.term.selection {
            selection.update(point, side);
        }
    }
    pub fn cursor(&self) -> Point {
        let mut cursor = self.term.grid().cursor.point;
        cursor.line = if self.term.mode().contains(TermMode::SHOW_CURSOR) {
            Line(cursor.line.0 + self.term.grid().display_offset() as i32)
        } else { Line(-1) };
        cursor
    }
    pub fn grid(&self) -> ReplayGrid {
        let offset = self.term.grid().display_offset() as i32;
        // Keep the viewport selection independent of ANSI reverse video.
        let mut selection = self.term.selection.as_ref().and_then(|s| s.to_range(&self.term));
        if let Some(range) = &mut selection {
            range.start.line.0 += offset;
            range.end.line.0 += offset;
        }
        let rows = (0..self.size.rows).map(|row|
            self.term.grid()[Line(row as i32 - offset)][..Column(self.size.columns)].to_vec()
        ).collect();
        ReplayGrid { columns: self.size.columns, rows, cursor: self.cursor(), selection }
    }
}
pub(super) fn key(key: &str, ctrl: bool, alt: bool, shift: bool, app: bool) -> Option<String> {
    let arrow = match key { "up" => Some('A'), "down" => Some('B'), "right" => Some('C'), "left" => Some('D'), _ => None };
    let data = if let Some(end) = arrow {
        if ctrl || alt || shift { format!("\x1b[1;{}{}", 1 + usize::from(shift) + 2 * usize::from(alt) + 4 * usize::from(ctrl), end) }
        else { format!("\x1b{}{}", if app { 'O' } else { '[' }, end) }
    } else if ctrl && key.len() == 1 && key.as_bytes()[0].is_ascii_alphabetic() {
        ((key.as_bytes()[0].to_ascii_uppercase() - b'A' + 1) as char).to_string()
    } else { match key {
        "enter" => "\r".into(), "tab" if shift => "\x1b[Z".into(), "tab" => "\t".into(), "escape" => "\x1b".into(),
        "backspace" => "\x7f".into(), "delete" => "\x1b[3~".into(), "home" => "\x1b[H".into(), "end" => "\x1b[F".into(),
        "pageup" => "\x1b[5~".into(), "pagedown" => "\x1b[6~".into(),
        "f1" => "\x1bOP".into(), "f2" => "\x1bOQ".into(), "f3" => "\x1bOR".into(), "f4" => "\x1bOS".into(),
        "f5" => "\x1b[15~".into(), "f6" => "\x1b[17~".into(), "f7" => "\x1b[18~".into(), "f8" => "\x1b[19~".into(),
        "f9" => "\x1b[20~".into(), "f10" => "\x1b[21~".into(), "f11" => "\x1b[23~".into(), "f12" => "\x1b[24~".into(),
        _ if alt && key.chars().count() == 1 => key.to_string(), _ => return None,
    }};
    Some(if alt && arrow.is_none() { format!("\x1b{data}") } else { data })
}
