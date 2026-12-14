//! Completion data for the fixed desktop slash commands.

use std::ops::Range;
use pion_native_dev::conversation_state::RETIRED_SLASH_NAME;

#[derive(Clone, Copy)]
pub(crate) struct Command {
    pub name: &'static str,
    pub description: &'static str,
    pub source: &'static str,
    pub level: Option<&'static str>,
}

impl Command {
    pub fn key(self) -> &'static str { self.level.unwrap_or(self.name) }

    pub fn text(self) -> String {
        match self.level {
            Some(level) => format!("/thinking {level}"),
            None => format!("/{}", self.name),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Trigger {
    pub token: Range<usize>,
    pub prefix: String,
    pub levels: bool,
}

impl Trigger {
    pub fn rows(&self, levels: &[&'static str]) -> Vec<Command> {
        let mut rows: Vec<_> = matching(&self.prefix).collect();
        if self.levels {
            let prefix = self.prefix.strip_prefix("thinking ").unwrap_or_default();
            rows.extend(levels.iter().filter(|level| level.starts_with(prefix)).map(|&level| Command {
                name: "thinking", description: "切换思考等级", source: "builtin", level: Some(level),
            }));
        }
        rows
    }
}

const COUNT: usize = 32;
static CATALOG: [Command; COUNT] =
    parse_catalog(include_str!("../../../src/shared/slash-commands.ts").as_bytes());

// Parse the checked-in layout at compile time. Unexpected syntax fails the build.
const fn parse_catalog(mut ts: &'static [u8]) -> [Command; COUNT] {
    const HEADER: &[u8] = b"export const DESKTOP_SLASH_COMMANDS: SlashCommandInfo[] = [";
    assert!(ts.len() <= 16 * 1024, "slash command source exceeds byte cap");
    loop {
        assert!(!ts.is_empty(), "missing desktop slash command array");
        if equal(next_line(&mut ts), HEADER) {
            break;
        }
    }

    let mut commands = [Command {
        name: "",
        description: "",
        source: "",
        level: None,
    }; COUNT];
    let mut i = 0;
    loop {
        assert!(!ts.is_empty(), "missing end of desktop slash command array");
        let mut row = next_line(&mut ts);
        if matches!(row, [b']']) { break; }
        require(&mut row, b"  { name: ");
        let name = quoted(&mut row, 64);
        let mut j = 0;
        while j < name.len() {
            let byte = name.as_bytes()[j];
            assert!(
                slug_byte(byte) && !byte.is_ascii_uppercase(),
                "invalid command slug"
            );
            j += 1;
        }
        require(&mut row, b", description: ");
        let description = quoted(&mut row, 256);
        require(&mut row, b", source: ");
        let source = quoted(&mut row, 7);
        assert!(
            equal(source.as_bytes(), b"builtin") || equal(source.as_bytes(), b"pion"),
            "invalid command source"
        );
        require(&mut row, b" }");
        assert!(matches!(row, [] | [b',']), "unexpected desktop slash command row suffix");
        // The shared source can still include the retired entry; never offer it.
        if equal(name.as_bytes(), RETIRED_SLASH_NAME.as_bytes()) { continue; }
        assert!(i < commands.len(), "too many desktop slash commands");
        commands[i] = Command {
            name,
            description,
            source,
            level: None,
        };
        i += 1;
    }
    assert!(i == commands.len(), "missing desktop slash command rows");
    commands
}

const fn next_line(ts: &mut &'static [u8]) -> &'static [u8] {
    let mut n = 0;
    while n < ts.len() && ts[n] != b'\n' {
        n += 1;
    }
    let (line, rest) = ts.split_at(n);
    *ts = if rest.is_empty() { rest } else { rest.split_at(1).1 };
    if matches!(line, [.., b'\r']) {
        line.split_at(n - 1).0
    } else {
        line
    }
}

const fn starts_with(bytes: &[u8], prefix: &[u8]) -> bool {
    if bytes.len() < prefix.len() {
        return false;
    }
    let mut i = 0;
    while i < prefix.len() {
        if bytes[i] != prefix[i] {
            return false;
        }
        i += 1;
    }
    true
}

const fn equal(bytes: &[u8], expected: &[u8]) -> bool {
    bytes.len() == expected.len() && starts_with(bytes, expected)
}

const fn require(bytes: &mut &'static [u8], prefix: &[u8]) {
    assert!(starts_with(bytes, prefix), "unexpected desktop slash command syntax");
    *bytes = bytes.split_at(prefix.len()).1;
}

const fn quoted(bytes: &mut &'static [u8], cap: usize) -> &'static str {
    require(bytes, b"'");
    let mut n = 0;
    while n < bytes.len() && bytes[n] != b'\'' {
        assert!(
            n < cap && bytes[n] != b'\\' && !bytes[n].is_ascii_control(),
            "invalid command literal"
        );
        n += 1;
    }
    assert!(n > 0 && n < bytes.len(), "expected nonempty command literal");
    let (value, rest) = bytes.split_at(n);
    *bytes = rest.split_at(1).1;
    match std::str::from_utf8(value) {
        Ok(value) => value,
        Err(_) => panic!("invalid command UTF-8"),
    }
}

const fn slug_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-'
}

// Tab and Unicode space separators; line breaks never count as indentation.
fn horizontal_space(ch: char) -> bool {
    matches!(
        ch,
        '\t' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

/// Return the full replacement span and the lowercase prefix up to the caret.
pub(crate) fn trigger(text: &str, selection: Range<usize>) -> Option<Trigger> {
    if selection.start != selection.end {
        return None;
    }
    let leading = text.trim_start_matches(horizontal_space);
    let token_start = text.len() - leading.len();
    let name = leading.strip_prefix('/')?;
    let name_start = token_start + 1;
    let token_end = name_start + name.bytes().take_while(|&byte| slug_byte(byte)).count();
    let caret = selection.start;
    let thinking = text[name_start..token_end].eq_ignore_ascii_case("thinking");
    if thinking && caret > token_end {
        let argument = text[token_end..].trim_start_matches(horizontal_space);
        let start = text.len() - argument.len();
        let end = start + argument.bytes().take_while(|&b| slug_byte(b)).count();
        if start == token_end || !(start..=end).contains(&caret) || !text[end..].trim().is_empty() {
            return None;
        }
        return Some(Trigger {
            token: token_start..end,
            prefix: format!("thinking {}", text[start..caret].to_ascii_lowercase()),
            levels: true,
        });
    }
    if !(name_start..=token_end).contains(&caret)
        || text[token_end..].chars().next().is_some_and(|ch| !ch.is_whitespace())
    {
        return None;
    }
    Some(Trigger {
        token: token_start..token_end,
        prefix: text[name_start..caret].to_ascii_lowercase(),
        levels: thinking && caret == token_end && caret == text.len(),
    })
}

pub(crate) fn matching(prefix: &str) -> impl Iterator<Item = Command> + '_ {
    CATALOG
        .iter()
        .copied()
        .filter(move |command| command.name.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_catalog_is_bounded_and_ordered() {
        fn assert_copy<T: Copy>() {}
        assert_copy::<Command>();
        let rows: Vec<Command> = matching("").collect();
        assert_eq!(rows.len(), COUNT);
        assert!(matching("agents").next().is_none());
        assert_eq!(matching("verify").next().map(|row| row.name), Some("verify"));
        assert_eq!(rows[0].name, "settings");
        assert_eq!(rows[0].description, "打开 Oneiron 设置");
        assert_eq!(rows[29].name, "stats");
        assert_eq!(matching("que").next().unwrap().name, "queue");
        assert_eq!(matching("key").next().unwrap().name, "keyword");
        for (i, row) in rows.iter().enumerate() {
            assert!((1..=64).contains(&row.name.len()));
            assert!((1..=256).contains(&row.description.len()));
            assert_eq!(row.source, if i < 26 { "builtin" } else { "pion" });
            assert!(!rows[..i].iter().any(|other| other.name == row.name));
        }
    }

    #[test]
    fn matching_uses_exact_prefix_in_catalog_order() {
        assert!(matching("CO").next().is_none());
        assert!(matching("opy").next().is_none());
        assert!(matching("/co").next().is_none());
        assert!(matching("model ").next().is_none());
        assert_eq!(matching("model").next().unwrap().name, "model");
        assert_eq!(
            matching("co").map(|row| row.name).collect::<Vec<_>>(),
            ["compact", "copy"]
        );
    }

    #[test]
    fn caret_controls_prefix_but_replacement_covers_full_token() {
        let mut text = "\u{3000}\t/MoDeL 参数\r\n第二行".to_owned();
        for (caret, prefix) in [(5, ""), (7, "mo"), (10, "model")] {
            let hit = trigger(&text, caret..caret).unwrap();
            assert_eq!(hit.token, 4..10);
            assert_eq!(hit.prefix, prefix);
        }
        for caret in [0, 1, 4, 11, 12, text.len(), text.len() + 1] {
            assert_eq!(trigger(&text, caret..caret), None);
        }
        assert_eq!(trigger(&text, 5..7), None);
        let token = trigger(&text, 7..7).unwrap().token;
        text.replace_range(token, "/model");
        assert_eq!(text, "\u{3000}\t/model 参数\r\n第二行");
        let bare = trigger("/\n参数", 1..1).unwrap();
        assert_eq!(bare.token, 0..1);
        assert!(bare.prefix.is_empty());
        assert_eq!(trigger("/A-9", 4..4).unwrap().prefix, "a-9");
    }

    #[test]
    fn thinking_offers_only_runtime_levels_and_replaces_one_argument() {
        let rows = |draft: &str| trigger(draft, draft.len()..draft.len()).unwrap()
            .rows(&["off", "medium", "high"]).into_iter().map(Command::text).collect::<Vec<_>>();
        assert_eq!(rows("/thinking"), ["/thinking", "/thinking off", "/thinking medium", "/thinking high"]);
        assert_eq!(rows("/thinking "), ["/thinking off", "/thinking medium", "/thinking high"]);
        assert_eq!(rows("/thinking m"), ["/thinking medium"]);
        assert!(rows("/thinking x").is_empty());
        let mut text = "  /Thinking  HIgh ".to_owned();
        let hit = trigger(&text, 15..15).unwrap();
        let item = hit.rows(&["off", "high"])[0];
        text.replace_range(hit.token, &item.text());
        assert_eq!(text, "  /thinking high ");
        for draft in ["/thinking h extra", "/thinking\nh", "/model h", "/thinking @"] {
            assert!(trigger(draft, draft.len()..draft.len()).is_none());
        }
    }

    #[test]
    fn rejects_prose_and_nonleading_or_invalid_tokens() {
        for (text, caret) in [
            ("hello /mo", 9),
            (" \n/mo", 5),
            ("\r/mo", 4),
            ("\u{2028}/mo", 6),
            ("/mo_", 3),
            ("/mo模型", 3),
            ("//mo", 1),
        ] {
            assert_eq!(trigger(text, caret..caret), None);
        }
    }
}
