//! Draft-image numbering only. Text-reference chips and generated artifacts have
//! separate identities; a generated image requires a future private receipt
//! adapter before it can participate here. No path, bytes or model operations.
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageReferenceInsertion { pub range: Range<usize>, pub text: String }

/// UTF-16 offsets are the native EntityInputHandler contract. Reject positions
/// inside a surrogate pair instead of rounding a cursor onto another character.
pub fn insertion(text: &str, selection: Range<usize>, id: &str, ordered_ids: &[String]) -> Option<ImageReferenceInsertion> {
    replace_with(text, selection, &numbered_token(id, ordered_ids)?)
}

fn numbered_token(id: &str, ordered_ids: &[String]) -> Option<String> {
    if ordered_ids.len() > 32 || ordered_ids.iter().filter(|member| member.as_str() == id).count() != 1 { return None; }
    Some(format!("@\"图像 {}\"", ordered_ids.iter().position(|member| member == id)? + 1))
}

fn byte_range(text: &str, selection: &Range<usize>) -> Option<Range<usize>> {
    if selection.start > selection.end { return None; }
    let mut offset = 0;
    let mut start = (selection.start == 0).then_some(0);
    let mut end = (selection.end == 0).then_some(0);
    for (byte, c) in text.char_indices() {
        offset += c.len_utf16();
        if offset == selection.start { start = Some(byte + c.len_utf8()); }
        if offset == selection.end { end = Some(byte + c.len_utf8()); }
    }
    Some(start?..end?)
}

pub fn replace_with(text: &str, selection: Range<usize>, token: &str) -> Option<ImageReferenceInsertion> {
    let bytes = byte_range(text, &selection)?;
    let before = text[..bytes.start].chars().next_back();
    let after = text[bytes.end..].chars().next();
    let prefix = if before.is_some_and(|c| !c.is_whitespace()) { " " } else { "" };
    let suffix = if after.is_some_and(char::is_whitespace) { "" } else { " " };
    Some(ImageReferenceInsertion { range: selection, text: format!("{prefix}{token}{suffix}") })
}

#[derive(Clone)]
struct Binding { id: String, range: Range<usize>, token: String }

/// Editor-local provenance, never serialized. A manual edit or IME session retires it.
#[derive(Clone, Default)]
pub struct ImageReferenceTokens {
    bindings: Vec<Binding>,
    // Also reject silent/out-of-band editor writes. Change events retire
    // provenance even for same-value edits; this is only an extra fence.
    text: Option<String>,
}

impl ImageReferenceTokens {
    /// Plan an explicit editor edit and update only the spans it actually touched.
    pub fn edit(&mut self, text: &str, plan: &ImageReferenceInsertion, image: Option<&str>) -> Option<String> {
        let bytes = byte_range(text, &plan.range)?;
        if self.text.as_deref() != Some(text) { self.clear(); }
        self.bindings.retain_mut(|binding| {
            if binding.range.end <= bytes.start { return true; }
            if binding.range.start < bytes.end { return false; }
            binding.range.start = binding.range.start - bytes.end + bytes.start + plan.text.len();
            binding.range.end = binding.range.end - bytes.end + bytes.start + plan.text.len();
            true
        });
        if let Some(id) = image {
            let token = plan.text.trim();
            let start = bytes.start + plan.text.len() - plan.text.trim_start().len();
            self.bindings.push(Binding { id: id.into(), range: start..start + token.len(), token: token.into() });
            self.bindings.sort_by_key(|binding| binding.range.start);
        }
        let next = format!("{}{}{}", &text[..bytes.start], plan.text, &text[bytes.end..]);
        self.text = (!self.bindings.is_empty()).then(|| next.clone());
        Some(next)
    }

    /// Remap exact program-owned spans by ID. Removed images lose just their token,
    /// never surrounding prose. Byte positions are only internal to this editor.
    pub fn remap(&mut self, text: &str, ids: &[String], selection: &mut Range<usize>) -> Option<String> {
        if self.text.as_deref() != Some(text) { self.clear(); return None; }
        let mut next = String::new();
        let mut previous = 0;
        let mut bindings = Vec::new();
        let original_selection = selection.clone();
        let mut mapped_selection = selection.clone();
        for binding in &self.bindings {
            if binding.range.start < previous || text.get(binding.range.clone()) != Some(binding.token.as_str()) {
                self.clear();
                return None;
            }
            next.push_str(&text[previous..binding.range.start]);
            let start = next.len();
            let token = numbered_token(&binding.id, ids);
            let count = token.as_ref().map_or(0, String::len);
            let map_position = |original: usize, mapped: usize| {
                if original <= binding.range.start { mapped }
                else if token.as_deref() == Some(binding.token.as_str()) { start + (original - binding.range.start) }
                else if original < binding.range.end { start }
                else { start + count + (original - binding.range.end) }
            };
            mapped_selection.start = map_position(original_selection.start, mapped_selection.start);
            mapped_selection.end = map_position(original_selection.end, mapped_selection.end);
            if let Some(token) = token {
                next.push_str(&token);
                bindings.push(Binding { id: binding.id.clone(), range: start..next.len(), token });
            }
            previous = binding.range.end;
        }
        next.push_str(&text[previous..]);
        self.bindings = bindings;
        self.text = (!self.bindings.is_empty()).then(|| next.clone());
        if next == text { return None; }
        *selection = mapped_selection;
        Some(next)
    }

    pub fn clear(&mut self) { self.bindings.clear(); self.text = None; }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ids() -> Vec<String> { vec!["real-A".into(), "real-B".into()] }
    #[test]
    fn exact_utf16_selection_preserves_prefix_suffix_and_number_order() {
        let plan = insertion("前😀后", 3..3, "real-B", &ids()).unwrap();
        assert_eq!(plan.range, 3..3); assert_eq!(plan.text, " @\"图像 2\" ");
        assert!(insertion("前😀后", 2..2, "real-A", &ids()).is_none());
        assert_eq!(insertion("aXXz", 1..3, "real-A", &ids()).unwrap().text, " @\"图像 1\" ");
        assert!(insertion("x", 2..2, "real-A", &ids()).is_none());
        assert!(insertion("x", 0..0, "removed", &ids()).is_none());
        assert!(insertion("x", 0..0, "real-A", &["real-A".into(), "real-A".into()]).is_none());
    }
    #[test]
    fn reorder_and_remove_only_touch_program_inserted_spans() {
        let mut tokens = ImageReferenceTokens::default();
        let prose = "😀 @\"图像 2\"";
        let end = prose.encode_utf16().count();
        let plan = insertion(prose, end..end, "real-B", &ids()).unwrap();
        let text = tokens.edit(prose, &plan, Some("real-B")).unwrap();
        let mut caret = text.len()..text.len();
        let reordered = tokens.remap(&text, &["real-B".into(), "real-A".into()], &mut caret).unwrap();
        assert_eq!(reordered, format!("{prose} @\"图像 1\" "));
        assert_eq!(tokens.clone().remap(&reordered, &["real-A".into()], &mut caret).unwrap(), format!("{prose}  "));
        tokens.clear(); // Same-value manual edit still retires the binding.
        assert!(tokens.remap(&reordered, &ids(), &mut caret).is_none());
    }

    #[test]
    fn removal_preserves_selection_inside_an_unchanged_token() {
        let mut tokens = ImageReferenceTokens::default();
        let plan = insertion("😀", 2..2, "real-A", &ids()).unwrap();
        let text = tokens.edit("😀", &plan, Some("real-A")).unwrap();
        let end = text.encode_utf16().count();
        let plan = insertion(&text, end..end, "real-B", &ids()).unwrap();
        let text = tokens.edit(&text, &plan, Some("real-B")).unwrap();
        let before = "😀 @\"图".len();
        let mut caret = before..before;
        assert!(tokens.remap(&text, &["real-A".into()], &mut caret).is_some());
        assert_eq!(caret, before..before);
    }
}
