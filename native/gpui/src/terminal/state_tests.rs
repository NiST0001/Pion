//! Source regressions only. Run with the parent's unified verification approval.
use super::*;
use alacritty_terminal::{event::{Event, EventListener}, grid::Dimensions, term::cell::Flags};
fn vt() -> Vt {
    Vt::new(Metadata { terminal_id: "terminal-1".into(), cwd: "/isolated/a".into(), shell: "/bin/sh".into(), sequence: 0, exit_code: None }, Size::bounded(80, 24), 7)
}
fn output(sequence: u64, data: &str) -> Output {
    Output { terminal_id: "terminal-1".into(), sequence, data: data.into(), reset: false, exit_code: None, lost_output: false, cursor: None }
}
#[test]
fn terminal_metadata_and_output_schema_preserve_source_fields() {
    let meta: Metadata = serde_json::from_str(r#"{"terminalId":"terminal-1","cwd":"/isolated/a","shell":"/bin/sh","sequence":4,"exitCode":null}"#).unwrap();
    assert!(meta.valid());
    assert_eq!(meta.sequence, 4);
    let output: Output = serde_json::from_str(r#"{"terminalId":"terminal-1","sequence":4,"data":"text","reset":false,"exitCode":null,"cursor":null}"#).unwrap();
    assert_eq!(output.terminal_id, meta.terminal_id);
    assert!(!output.lost_output);
    assert_eq!(output.data, "text");
}
#[test]
fn terminal_geometry_has_no_product_maximum() {
    assert_eq!(Size::bounded(501, 1001), Size { columns: 501, rows: 1001 });
    assert_eq!(Size::bounded(2, 1), Size { columns: 2, rows: 1 });
}
#[test]
fn parser_keeps_ansi_wide_combining_and_alternate_screen() {
    let mut v = vt();
    assert!(v.output(output(1, "\x1b[31m中e\u{301}")));
    let grid = v.grid();
    assert_eq!(grid.rows[0][0].c, '中');
    assert!(grid.rows[0][0].flags.contains(Flags::WIDE_CHAR));
    assert!(grid.rows[0][1].flags.contains(Flags::WIDE_CHAR_SPACER));
    assert_eq!(grid.rows[0][2].zerowidth(), Some(&['\u{301}'][..]));
    // Full-screen programs explicitly position the alternate-screen cursor.
    assert!(v.output(output(2, "\x1b[?1049h\x1b[HALT")));
    assert_eq!(v.grid().rows[0][0].c, 'A');
    assert!(v.output(output(3, "\x1b[?1049l")));
    assert_eq!(v.grid().rows[0][0].c, '中');
}
#[test]
fn terminal_selection_tracks_scrollback_and_preserves_wide_and_combining_text() {
    let mut v = vt();
    v.resize(Size::bounded(20, 2));
    assert!(v.output(output(1, "中e\u{301} test\r\nnext\r\nlast")));
    v.scroll(1);
    let at = |col| (Point::new(0, Column(col)), Side::Left);
    v.select(at(1), Some(1));
    v.select(at(3), None);
    assert_eq!(v.term.selection_to_string().as_deref(), Some("中e\u{301}"));
    let grid = v.grid();
    let range = grid.selection.unwrap();
    assert!(range.contains(Point::new(Line(0), Column(1))));
    assert!(!range.contains(Point::new(Line(0), Column(3))));
    assert!(!grid.rows[0][0].flags.contains(Flags::INVERSE));
    v.select(at(5), Some(2));
    assert_eq!(v.term.selection_to_string().as_deref(), Some("test"));
    v.follow_input();
    assert!(v.term.selection.is_none());
    assert_eq!(v.term.grid().display_offset(), 0);
}

#[test]
fn split_escape_sequences_survive_reads_resize_and_scrollback() {
    let mut v = vt();
    assert!(v.output(output(1, "\x1b[3")));
    v.resize(Size::bounded(60, 16));
    assert!(v.output(output(2, "1mred")));
    assert_eq!(v.grid().rows[0][0].c, 'r');
    assert_eq!(v.grid().rows.len(), 16);
    assert_eq!(v.grid().columns, 60);
    for n in 3..3303 { assert!(v.output(output(n, "\r\nline"))); }
    assert!(v.term.grid().history_size() <= 3000);
    v.scroll(10);
    assert_eq!(v.grid().rows.len(), 16);
}
#[test]
fn private_pages_hold_after_until_final_suffix_and_refuse_replay() {
    let mut v = vt();
    let mut first = output(8, "one"); first.reset = true; first.cursor = Some("page-1".into());
    assert!(v.output(first)); assert_eq!(v.sequence, 0); assert_eq!(v.cursor.as_deref(), Some("page-1"));
    let mut wrong = output(9, "bad"); wrong.cursor = Some("page-2".into());
    assert!(!v.output(wrong)); assert_eq!(v.sequence, 0);
    let mut repeated = output(8, "bad"); repeated.cursor = Some("page-1".into());
    assert!(!v.output(repeated));
    assert!(v.output(output(8, "two"))); assert_eq!(v.sequence, 8); assert!(v.cursor.is_none());
    let text: String = v.grid().rows[0].iter().take(6).map(|c| c.c).collect();
    assert_eq!(text, "onetwo"); assert!(!v.lost);
    assert!(!v.output(output(8, "duplicate"))); assert!(!v.output(output(7, "old")));
}
#[test]
fn complete_output_identity_and_reset_are_explicit() {
    let mut v = vt();
    let mut foreign = output(1, "bad"); foreign.terminal_id = "other".into();
    assert!(!v.output(foreign));
    assert!(v.output(output(1, &"x".repeat(16 * 1024 + 1)))); assert_eq!(v.sequence, 1);
    assert!(v.output(output(2, "old")));
    let mut reset = output(5, "new"); reset.reset = true; reset.lost_output = true;
    assert!(v.output(reset)); assert!(v.lost); assert_eq!(v.grid().rows[0][0].c, 'n');
    let mut exit = output(5, ""); exit.exit_code = Some(130);
    assert!(v.output(exit)); assert_eq!(v.meta.exit_code, Some(130)); assert!(!v.closed);
}
#[test]
fn normal_incremental_pages_keep_device_replies_without_false_loss() {
    let mut v = vt();
    let mut first = output(2, "abc"); first.cursor = Some("delta-page".into());
    assert!(v.output(first));
    assert!(v.output(output(2, "\x1b[6n")));
    assert!(!v.lost); assert!(!v.replies().is_empty());
    let mut initial = output(3, "safe"); initial.reset = true;
    assert!(v.output(initial)); assert!(!v.lost);
}
#[test]
fn engine_events_drop_osc_and_only_allow_bounded_dsr_da() {
    let listener = Listener::default();
    listener.send_event(Event::Title("secret".into()));
    listener.send_event(Event::PtyWrite("\x1b]52;c;ZXZpbA==\x07".into()));
    assert!(!device_reply("\x1b]52;c;ZXZpbA==\x07"));
    assert!(!device_reply("\x1b[1;2R\nrun-command"));
    assert!(device_reply("\x1b[24;80R")); assert!(device_reply("\x1b[?6c"));
    let mut v = vt();
    assert!(v.output(output(1, "\x1b]52;c;ZXZpbA==\x07\x1b]0;title\x07\x1b]8;;https://example.test\x07label\x1b]8;;\x07")));
    assert!(v.replies().is_empty());
}
#[test]
fn keys_app_cursor_ctrl_alt_and_bracketed_paste_preserve_full_text() {
    assert_eq!(key("up", false, false, false, false).as_deref(), Some("\x1b[A"));
    assert_eq!(key("up", false, false, false, true).as_deref(), Some("\x1bOA"));
    assert_eq!(key("c", true, false, false, false).as_deref(), Some("\x03"));
    assert_eq!(key("x", false, true, false, false).as_deref(), Some("\x1bx"));
    assert_eq!(key("tab", false, false, false, false).as_deref(), Some("\t"));
    assert_eq!(key("f12", false, false, false, false).as_deref(), Some("\x1b[24~"));
    let mut v = vt(); assert!(v.output(output(1, "\x1b[?2004h")));
    assert_eq!(v.paste("中\ntext").as_deref(), Some("\x1b[200~中\ntext\x1b[201~"));
    assert!(!v.paste("\x1b[201~").unwrap().contains("\x1b[201~\x1b[201~"));
    let text = "x".repeat(32 * 1024);
    assert_eq!(v.paste(&text), Some(format!("\x1b[200~{text}\x1b[201~")));
}
