//! Editor-local recognition of the legacy native `@` file query at the caret.

use std::ops::Range;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InlineTrigger {
    /// UTF-16 offsets into the original draft.
    pub range: Range<usize>,
    pub query: String,
}

pub(crate) fn derive(text: &str, selection: Range<usize>, composing: bool) -> Option<InlineTrigger> {
    if composing || selection.start != selection.end { return None; }
    let caret = byte_offset(text, selection.start)?;
    let prefix = &text[..caret];
    let (start, marker) = prefix.char_indices().rev().find(|&(_, c)| matches!(c, '@' | '＠'))?;
    let before = &prefix[..start];
    if before.chars().next_back().is_some_and(|c| !c.is_whitespace()) { return None; }
    let query = &prefix[start + marker.len_utf8()..];
    // The native list protocol caps the query at 256 UTF-16 units. Quotes
    // denote completed tokens, not live queries.
    if query.encode_utf16().count() > 256 || query.chars().any(|c| {
        c.is_whitespace() || c.is_control() || matches!(c, '"' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{fffd}')
    }) { return None; }
    Some(InlineTrigger { range: before.encode_utf16().count()..selection.start, query: query.into() })
}

fn byte_offset(text: &str, units: usize) -> Option<usize> {
    let mut remaining = units;
    for (offset, c) in text.char_indices() {
        if remaining == 0 { return Some(offset); }
        remaining = remaining.checked_sub(c.len_utf16())?;
    }
    (remaining == 0).then_some(text.len())
}

pub(crate) fn byte_range(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    if range.start > range.end { return None; }
    Some(byte_offset(text, range.start)?..byte_offset(text, range.end)?)
}

/// Keep the native inline spelling: a JSON-quoted project-relative path.
/// Node's send-time file wrapper separately uses the receipt's basename.
pub(crate) fn reference_token(path: &str) -> Option<String> {
    Some(format!("@{}", serde_json::to_string(path).ok()?))
}

pub(crate) fn replacement(text: &str, trigger: &InlineTrigger, path: &str) -> Option<(String, String)> {
    let range = byte_range(text, trigger.range.clone())?;
    let token = reference_token(path)?;
    let mut next = String::with_capacity(text.len() - range.len() + token.len());
    next.push_str(&text[..range.start]);
    next.push_str(&token);
    next.push_str(&text[range.end..]);
    Some((token, next))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_native_query_before_a_collapsed_utf16_caret() {
        assert_eq!(derive("@", 1..1, false), Some(InlineTrigger { range: 0..1, query: String::new() }));
        let draft = "😀 ＠文😀 keep";
        assert_eq!(derive(draft, 7..7, false), Some(InlineTrigger { range: 3..7, query: "文😀".into() }));
        assert!(derive(draft, 6..6, false).is_none()); // inside surrogate pair
        assert!(derive(draft, 7..8, false).is_none());
        assert!(derive(draft, 7..7, true).is_none());
    }

    #[test]
    fn rejects_emails_completed_tokens_and_out_of_protocol_queries() {
        for text in ["mail@example.com", "word＠file", "@a@b", "@file trailing", "@a\n", "@\"src/a.rs\"", "@\u{202e}"] {
            let tail = text.encode_utf16().count();
            assert!(derive(text, tail..tail, false).is_none(), "{text:?}");
        }
        let text = format!("@{}", "😀".repeat(129));
        assert!(derive(&text, 259..259, false).is_none());
    }

    #[test]
    fn replacement_quotes_the_path_and_preserves_both_sides() {
        let text = "😀 @src\nKeep 😀";
        let trigger = derive(text, 7..7, false).unwrap();
        let (token, next) = replacement(text, &trigger, "src/quoted \"name\".rs").unwrap();
        assert_eq!(token, r#"@"src/quoted \"name\".rs""#);
        assert_eq!(next, format!("😀 {token}\nKeep 😀"));
    }
}
