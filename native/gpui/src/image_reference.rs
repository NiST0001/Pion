//! Draft-image numbering only. Text-reference chips and generated artifacts have
//! separate identities; a generated image requires a future private receipt
//! adapter before it can participate here. No path, bytes or model operations.
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageReferenceInsertion { pub range: Range<usize>, pub text: String }

/// UTF-16 offsets are the native EntityInputHandler contract. Reject positions
/// inside a surrogate pair instead of rounding a cursor onto another character.
pub fn insertion(text: &str, selection: Range<usize>, id: &str, ordered_ids: &[String]) -> Option<ImageReferenceInsertion> {
    if selection.start > selection.end || ordered_ids.len() > 32 { return None; }
    let mut offset = 0;
    let mut start = (selection.start == 0).then_some(0);
    let mut end = (selection.end == 0).then_some(0);
    for (byte, c) in text.char_indices() {
        offset += c.len_utf16();
        if offset == selection.start { start = Some(byte + c.len_utf8()); }
        if offset == selection.end { end = Some(byte + c.len_utf8()); }
    }
    let start = start?; let end = end?;
    let number = ordered_ids.iter().position(|member| member == id)? + 1;
    if ordered_ids.iter().filter(|member| member.as_str() == id).count() != 1 { return None; }
    let before = text[..start].chars().next_back();
    let after = text[end..].chars().next();
    let prefix = if before.is_some_and(|c| !c.is_whitespace()) { " " } else { "" };
    let suffix = if after.is_some_and(char::is_whitespace) { "" } else { " " };
    Some(ImageReferenceInsertion { range: selection, text: format!("{prefix}@\"图像 {number}\"{suffix}") })
}

/// Keep the real ordered IDs after inserting a number. User edits retain text
/// authority: never infer spans or rewrite their prose. A changed image set/order
/// explicitly blocks Send AND Tab until the original order is restored, or the
/// user clears the body and composes a fresh draft.
#[derive(Default)]
pub struct ImageReferenceGuard { ids: Option<Vec<String>> }
impl ImageReferenceGuard {
    pub fn permits(&self, ordered_ids: &[String]) -> bool { self.ids.as_ref().is_none_or(|ids| ids == ordered_ids) }
    pub fn bind(&mut self, ordered_ids: &[String]) -> bool {
        if !self.permits(ordered_ids) { return false; }
        self.ids = Some(ordered_ids.to_vec()); true
    }
    pub fn clear(&mut self) { self.ids = None; }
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
    fn references_never_silently_retarget_after_remove_reorder_or_append() {
        let mut guard = ImageReferenceGuard::default(); assert!(guard.bind(&ids()));
        assert!(guard.permits(&ids()));
        assert!(!guard.permits(&["real-B".into()]));
        assert!(!guard.permits(&["real-B".into(), "real-A".into()]));
        assert!(!guard.bind(&["new".into()]));
        assert!(guard.permits(&ids()));
        guard.clear(); assert!(guard.bind(&["new".into()]));
    }
}
