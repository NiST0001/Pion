// Compile-only GPUI references; the platform functions are never invoked.
fn api_wiring() {
    let _: fn() -> gpui::Application = gpui_platform::application;
    let _: fn(&mut gpui::App) = gpui_component::init;
    let _ = std::any::type_name::<gpui_base::Button>();
    let _ = std::any::type_name::<gpui_component::button::Button>();
}

fn main() {
    api_wiring();
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use alacritty_terminal::{
        event::VoidListener,
        index::{Column, Line, Point},
        term::{Config, Term, TermMode, test::TermSize},
        vte::ansi::{Color, NamedColor, Processor},
    };
    use serde_json::Value;

    // The fixture is included only in test builds; no platform or PTY is started.
    const FIXTURE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../gpui-p0-terminal.json"));

    fn terminal(rows: usize, cols: usize) -> (Term<VoidListener>, Processor) {
        let config = Config { scrolling_history: 0, ..Config::default() };
        (Term::new(config, &TermSize::new(cols, rows), VoidListener), Processor::new())
    }

    fn point(row: usize, col: usize) -> Point {
        Point::new(Line(i32::try_from(row).expect("row fits i32")), Column(col))
    }

    fn number(v: &Value) -> usize {
        usize::try_from(v.as_u64().expect("expected unsigned integer")).expect("integer fits usize")
    }

    fn keys(v: &Value, allowed: &[&str]) {
        for key in v.as_object().expect("expected object").keys() {
            assert!(allowed.contains(&key.as_str()), "unsupported field {key}");
        }
    }

    fn checkpoint(t: &Term<VoidListener>, cp: &Value, rows: usize, cols: usize, context: &str) {
        keys(cp, &["afterChunk", "activeScreen", "screenRows", "cursor", "cellAssertions"]);
        assert!(["activeScreen", "screenRows", "cursor", "cellAssertions"].iter().any(|key| cp.get(key).is_some()), "{context}: empty checkpoint");
        if let Some(active) = cp.get("activeScreen") {
            let alternate = match active.as_str().expect("activeScreen string") {
                "primary" => false,
                "alternate" => true,
                other => panic!("{context}: unsupported activeScreen {other}"),
            };
            assert_eq!(t.mode().contains(TermMode::ALT_SCREEN), alternate, "{context}: activeScreen");
        }
        if let Some(screen) = cp.get("screenRows") {
            let expected = screen.as_array().expect("screenRows array");
            assert_eq!(expected.len(), rows, "{context}: screen row count");
            for (row, value) in expected.iter().enumerate() {
                let expected = value.as_str().expect("screen row string");
                assert_eq!(expected.chars().count(), cols, "{context}: row {row} width");
                let actual: String = (0..cols).map(|col| t.grid()[point(row, col)].c).collect();
                assert_eq!(actual, expected, "{context}: row {row}");
            }
        }
        if let Some(cursor) = cp.get("cursor") {
            keys(cursor, &["row", "col"]);
            let (row, col) = (number(&cursor["row"]), number(&cursor["col"]));
            assert!(row < rows && col < cols, "{context}: cursor out of bounds");
            assert_eq!(t.grid().cursor.point, point(row, col), "{context}: cursor");
        }
        if let Some(cells) = cp.get("cellAssertions") {
            let cells = cells.as_array().expect("cellAssertions array");
            assert!(!cells.is_empty(), "{context}: empty cellAssertions");
            for cell in cells {
                keys(cell, &["row", "col", "text", "foreground"]);
                let (row, col) = (number(&cell["row"]), number(&cell["col"]));
                assert!(row < rows && col < cols, "{context}: cell out of bounds");
                if let Some(text) = cell.get("text") {
                    assert_eq!(t.grid()[point(row, col)].c.to_string(), text.as_str().expect("cell text string"), "{context}: cell ({row},{col}) text");
                }
                if let Some(fg) = cell.get("foreground") {
                    keys(fg, &["kind", "index"]);
                    let color = match fg["kind"].as_str().expect("foreground kind") {
                        "default" => {
                            assert!(fg.get("index").is_none(), "{context}: default foreground index");
                            Color::Named(NamedColor::Foreground)
                        }
                        "ansi-index" => {
                            assert_eq!(number(&fg["index"]), 1, "{context}: unsupported ANSI index");
                            Color::Named(NamedColor::Red)
                        }
                        other => panic!("{context}: unsupported foreground {other}"),
                    };
                    assert_eq!(t.grid()[point(row, col)].fg, color, "{context}: cell ({row},{col}) foreground");
                }
                assert!(cell.get("text").is_some() || cell.get("foreground").is_some(), "{context}: empty cell assertion");
            }
        }
    }

    #[test]
    fn replay_fixture() {
        let fixture: Value = serde_json::from_str(FIXTURE).expect("terminal fixture JSON");
        assert_eq!(fixture["version"].as_u64(), Some(1), "fixture version");
        let cases = fixture["cases"].as_array().expect("cases array");
        assert!(!cases.is_empty(), "fixture has no cases");
        let mut ids = HashSet::new();
        for case in cases {
            keys(case, &["id", "initial", "chunks", "checkpoints"]);
            let id = case["id"].as_str().expect("case id");
            assert!(!id.is_empty() && ids.insert(id), "empty or duplicate case id: {id}");
            println!("case {id}");
            let initial = &case["initial"];
            keys(initial, &["rows", "cols"]);
            let (rows, cols) = (number(&initial["rows"]), number(&initial["cols"]));
            // Term's minimum geometry and this synthetic fixture's bounded scope.
            assert!((2..=100).contains(&rows) && (2..=100).contains(&cols), "case {id}: invalid geometry");
            let chunks = case["chunks"].as_array().expect("chunks array");
            let checkpoints = case["checkpoints"].as_array().expect("checkpoints array");
            assert!(!chunks.is_empty() && !checkpoints.is_empty(), "case {id}: empty chunks or checkpoints");
            for (index, cp) in checkpoints.iter().enumerate() {
                assert!(number(&cp["afterChunk"]) < chunks.len(), "case {id} checkpoint {index}: chunk out of bounds");
            }
            let (mut t, mut p) = terminal(rows, cols);
            for (chunk_index, chunk) in chunks.iter().enumerate() {
                let bytes: Vec<u8> = chunk.as_array().expect("chunk array").iter()
                    .map(|v| u8::try_from(number(v)).expect("byte out of range")).collect();
                p.advance(&mut t, &bytes);
                for (index, cp) in checkpoints.iter().enumerate().filter(|(_, cp)| number(&cp["afterChunk"]) == chunk_index) {
                    let context = format!("case {id} checkpoint {index} afterChunk {chunk_index}");
                    println!("  {context}");
                    checkpoint(&t, cp, rows, cols, &context);
                }
            }
        }
    }

    // Extra regression independent of the fixture: CSI split across three writes.
    #[test]
    fn split_csi() {
        let (mut t, mut p) = terminal(2, 6);
        p.advance(&mut t, b"A\x1b[");
        p.advance(&mut t, b"31");
        p.advance(&mut t, b"mR");
        checkpoint(&t, &serde_json::json!({
            "afterChunk": 2, "activeScreen": "primary", "screenRows": ["AR    ", "      "],
            "cursor": {"row": 0, "col": 2},
            "cellAssertions": [{"row": 0, "col": 1, "foreground": {"kind": "ansi-index", "index": 1}}]
        }), 2, 6, "split_csi");
    }
}
