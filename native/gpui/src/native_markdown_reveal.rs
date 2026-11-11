//! Project-owned reveal primitives. No dependency source is copied here.
//!
//! `MeasuredText` owns its StyledText leaf: receipts come from that exact leaf's
//! completed prepaint, not an independently shaped approximation. This adapter
//! serves user text and project-owned Markdown leaves. Dependency-private
//! leaves are deliberately outside this receipt pipeline.
use std::{cell::RefCell, ops::Range, rc::Rc};
use gpui::{App, Bounds, Element, ElementId, GlobalElementId, HighlightStyle,
    Hitbox, HitboxBehavior, InspectorElementId, IntoElement, LayoutId, Pixels,
    SharedString, StyledText, TextLayout, Window, px};
use gpui_base::{TextSelectionHandle, TextSelectionRegistration, TextSelectionRun};

const FRAME_BUDGET: usize = 256;
#[derive(Clone, Copy, Debug)]
struct Character {
    start: usize,
    end: usize,
    admitted: Option<u64>,
    committed: bool,
    complete: bool,
    queued: u64,
    live: bool,
}
/// Opaque to callers. Constructed only by MeasuredText::prepaint using its own
/// public TextLayout after delegate prepaint. Never transported across G1.
#[derive(Clone, Debug)]
struct OpaqueMeasureReceipt {
    revision: u64,
    visible: Vec<usize>,
    incomplete: bool,
}
#[derive(Debug)]
pub(crate) struct CharacterReveal {
    text: String,
    revision: u64,
    characters: Vec<Character>,
    receipt: Option<OpaqueMeasureReceipt>,
    scan_geometry: Option<(Bounds<Pixels>, Bounds<Pixels>)>,
    scan_first: usize,
    scan_next: usize,
}
impl CharacterReveal {
    pub(crate) fn new(text: &str, live: bool, now: u64) -> Self {
        let mut value = Self { text: String::new(), revision: 0,
            characters: Vec::new(), receipt: None, scan_geometry: None, scan_first: 0, scan_next: 0 };
        value.update(text, live, now);
        value
    }
    pub(crate) fn update(&mut self, text: &str, live: bool, now: u64) {
        if self.text == text { return; }
        let append = text.starts_with(&self.text);
        let from = if append { self.text.len() } else { self.characters.clear(); 0 };
        self.characters.extend(text[from..].char_indices().map(|(at, ch)| Character {
            start: from + at, end: from + at + ch.len_utf8(), admitted: None, committed: false, complete: false, queued: now, live,
        }));
        self.text = text.to_owned();
        self.revision = self.revision.wrapping_add(1);
        self.receipt = None;
        self.scan_geometry = None;
        self.scan_first = 0;
        self.scan_next = 0;
    }
    pub(crate) fn finish(&mut self) {
        for ch in &mut self.characters { ch.complete = true; ch.committed = true; }
    }
    /// A row barrier is held only by actually visible, still uncommitted glyphs.
    /// Missing/stale geometry keeps the pane conservative until a real paint.
    pub(crate) fn visible_pending(&self) -> bool {
        self.receipt.as_ref().filter(|r| r.revision == self.revision)
            .map_or_else(|| self.characters.iter().any(|ch| !ch.complete),
                |r| r.incomplete || r.visible.iter().any(|&i| !self.characters[i].committed))
    }
    pub(crate) fn has_visible_geometry(&self) -> bool {
        self.receipt.as_ref().filter(|receipt| receipt.revision == self.revision)
            .is_some_and(|receipt| receipt.incomplete || !receipt.visible.is_empty())
    }
    pub(crate) fn advance(&mut self, now: u64, line_start: u64) -> bool {
        let Some(receipt) = self.receipt.as_ref().filter(|r| r.revision == self.revision) else { return false; };
        let mut budget = FRAME_BUDGET;
        let mut tail = now.saturating_mul(1000).max(line_start.saturating_mul(1000));
        let mut running = receipt.incomplete;
        for &i in &receipt.visible {
            let ch = &mut self.characters[i];
            if ch.complete { continue; }
            let step = if ch.live { 2400 } else { 1200 }; // microseconds
            let cap = if ch.live { 440_000 } else { 220_000 };
            if ch.admitted.is_none() {
                if budget == 0 { running = true; continue; }
                budget -= 1;
                let deadline = ch.queued.saturating_mul(1000).saturating_add(cap);
                ch.admitted = Some(tail.min(deadline).max(now.saturating_mul(1000)).max(line_start.saturating_mul(1000)));
            }
            let start = ch.admitted.unwrap();
            tail = tail.max(start.saturating_add(step));
            ch.complete = ch.committed && now.saturating_mul(1000) >= start.saturating_add(if ch.live { 440_000 } else { 220_000 });
            running |= !ch.complete;
        }
        running
    }
    fn highlights(&self, now: u64) -> Vec<(Range<usize>, HighlightStyle)> {
        // One ordinary transparent suffix, plus a bounded active visible window.
        // Completed ranges collapse back into the default text run.
        let mut spans: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        for ch in &self.characters {
            if ch.complete { continue; }
            let fade = ch.admitted.map_or(1., |start| {
                1. - (now.saturating_mul(1000).saturating_sub(start) as f32
                    / if ch.live { 440_000. } else { 220_000. }).clamp(0., 1.)
            });
            if fade <= 0. { continue; }
            if let Some((range, style)) = spans.last_mut() {
                if range.end == ch.start && style.fade_out == Some(fade) {
                    range.end = ch.end; continue;
                }
            }
            spans.push((ch.start..ch.end, HighlightStyle { fade_out: Some(fade), ..Default::default() }));
        }
        spans
    }
}

/// Compose syntax/inline styles with per-character fade on disjoint UTF-8
/// ranges. Cached styles remain pure; each paint receives its own projection.
fn merge_styles(length: usize, base: &[(Range<usize>, HighlightStyle)],
    fades: &[(Range<usize>, HighlightStyle)]) -> Vec<(Range<usize>, HighlightStyle)> {
    let styles: Vec<_> = base.iter().chain(fades).collect();
    let mut events = Vec::with_capacity(styles.len() * 2);
    for (index, (range, _)) in styles.iter().enumerate() {
        let (start, end) = (range.start.min(length), range.end.min(length));
        if start < end { events.extend([(start, true, index), (end, false, index)]); }
    }
    events.sort_unstable(); // Ends before starts at the same byte boundary.
    let mut active = std::collections::BTreeSet::<usize>::new();
    let mut cursor = 0;
    let mut output: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    for (position, start, index) in events {
        if position > cursor && !active.is_empty() {
            let mut style = HighlightStyle::default();
            for &index in &active { style = style.highlight(styles[index].1); }
            if let Some((range, _)) = output.last_mut().filter(|(range, previous)|
                range.end == cursor && *previous == style) { range.end = position; }
            else { output.push((cursor..position, style)); }
        }
        if start { active.insert(index); } else { active.remove(&index); }
        cursor = position;
    }
    output
}

/// Original adapter over public GPUI APIs; selection registration remains on
/// this same leaf. No temporary height, secondary text measurement or web view.
pub(crate) struct MeasuredText {
    id: ElementId,
    text: SharedString,
    leaf: StyledText,
    reveal: Rc<RefCell<CharacterReveal>>,
    revision: u64,
    painted: Vec<usize>,
}
impl MeasuredText {
    pub(crate) fn new(id: impl Into<ElementId>, text: String,
        reveal: Rc<RefCell<CharacterReveal>>, now: u64, animate: bool) -> Self {
        Self::styled(id, text, reveal, now, animate, Vec::new())
    }
    pub(crate) fn styled(id: impl Into<ElementId>, text: String,
        reveal: Rc<RefCell<CharacterReveal>>, now: u64, animate: bool,
        styles: Vec<(Range<usize>, HighlightStyle)>) -> Self {
        let state = reveal.borrow();
        let revision = state.revision;
        let painted = state.characters.iter().enumerate()
            .filter_map(|(i, ch)| ch.admitted.filter(|start| *start <= now.saturating_mul(1000)).map(|_| i)).collect();
        let fades = if animate { state.highlights(now) } else { Vec::new() };
        let leaf = StyledText::new(text.clone()).with_highlights(merge_styles(text.len(), &styles, &fades));
        drop(state);
        Self { id: id.into(), text: text.into(), leaf, reveal, revision, painted }
    }
}
impl IntoElement for MeasuredText {
    type Element = Self;
    fn into_element(self) -> Self { self }
}
impl Element for MeasuredText {
    type RequestLayoutState = TextSelectionHandle;
    type PrepaintState = Hitbox;
    fn id(&self) -> Option<ElementId> { Some(self.id.clone()) }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(&mut self, id: Option<&GlobalElementId>, inspector: Option<&InspectorElementId>,
        window: &mut Window, cx: &mut App) -> (LayoutId, TextSelectionHandle) {
        let handle = window.with_element_state(id.expect("measured text requires stable id"),
            |previous: Option<TextSelectionHandle>, _| {
                let handle = previous.unwrap_or_else(|| TextSelectionHandle::new(self.text.clone(), cx));
                (handle.clone(), handle)
            });
        let (layout, ()) = self.leaf.request_layout(id, inspector, window, cx);
        (layout, handle)
    }
    fn prepaint(&mut self, id: Option<&GlobalElementId>, inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>, handle: &mut TextSelectionHandle, window: &mut Window, cx: &mut App) -> Hitbox {
        self.leaf.prepaint(id, inspector, bounds, &mut (), window, cx);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        handle.register(TextSelectionRegistration::new(hitbox.clone(), bounds)
            .with_text_bounds(vec![bounds]).with_rendered_element(handle, window, cx), window, cx);
        let mut state = self.reveal.borrow_mut();
        if state.revision == self.revision {
            let layout = self.leaf.layout();
            let clip = window.content_mask().bounds;
            let mut visible = Vec::new();
            let closest = |position| match layout.index_for_position(position) { Ok(i) | Err(i) => i };
            // Public shaped-layout lookup narrows the candidate byte window.
            // Include the boundary lines and then test exact clipped glyph boxes.
            let lower = closest(gpui::point(layout.bounds().left(), clip.top() - layout.line_height()));
            let upper = closest(gpui::point(layout.bounds().right(), clip.bottom() + layout.line_height()));
            let geometry = (clip, layout.bounds());
            let same_geometry = state.scan_geometry == Some(geometry);
            // Revalidate against THIS prepaint even when the box size is the
            // same: shaping and wrapping can change without resizing the box.
            let first = if same_geometry && state.receipt.as_ref().is_some_and(|r| r.incomplete) {
                if state.receipt.as_ref().is_some_and(|r|
                    r.visible.iter().any(|&i| !state.characters[i].committed)) {
                    state.scan_first
                } else { state.scan_next }
            } else { state.characters.partition_point(|ch| ch.end < lower) };
            let mut measured = 0;
            let mut incomplete = false;
            let mut next = first;
            for (i, ch) in state.characters.iter().enumerate().skip(first) {
                if ch.start > upper { break; }
                if ch.complete { continue; }
                if measured == 4096 { incomplete = true; next = i; break; }
                measured += 1;
                next = i + 1;
                let Some(glyph) = glyph_box(layout, ch.start, ch.end) else { continue; };
                if glyph.size.width > px(0.) && glyph.left() < clip.right() && glyph.right() > clip.left()
                    && glyph.top() < clip.bottom() && glyph.bottom() > clip.top() { visible.push(i); }
            }
            state.scan_geometry = Some(geometry);
            state.scan_first = first;
            state.scan_next = next;
            state.receipt = Some(OpaqueMeasureReceipt { revision: self.revision, visible, incomplete });
        }
        hitbox
    }
    fn paint(&mut self, id: Option<&GlobalElementId>, inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>, handle: &mut TextSelectionHandle, _: &mut Hitbox,
        window: &mut Window, cx: &mut App) {
        let layout = self.leaf.layout().clone();
        let projection = handle.update_runs(&[TextSelectionRun::new(self.text.clone(), layout.clone(), bounds)], cx);
        let color = gpui_base::Theme::global(cx).tokens.colors.selection;
        for range in projection.ranges().iter().flatten() {
            paint_selection(&layout, range.clone(), color, window);
        }
        self.leaf.paint(id, inspector, bounds, &mut (), &mut (), window, cx);
        let mut state = self.reveal.borrow_mut();
        if state.revision == self.revision {
            let visible = state.receipt.as_ref().map(|receipt| receipt.visible.clone()).unwrap_or_default();
            for i in visible {
                if self.painted.binary_search(&i).is_ok() { state.characters[i].committed = true; }
            }
        }
    }
}
/// Use the actual public shaped runs and wrap boundaries, including a scalar
/// starting exactly on a wrap. The text box's available width is never used as
/// a guessed final-glyph width. Newlines/zero-advance scalars have no own box.
fn glyph_box(layout: &TextLayout, start: usize, end: usize) -> Option<Bounds<Pixels>> {
    let mut byte_origin = 0;
    let mut y = layout.bounds().top();
    let height = layout.line_height();
    for line in layout.line_layouts() {
        if start < byte_origin + line.len() {
            let local = start.checked_sub(byte_origin)?;
            let mut x_origin = px(0.);
            let mut wrap = 0;
            for boundary in line.wrap_boundaries() {
                let glyph = &line.runs()[boundary.run_ix].glyphs[boundary.glyph_ix];
                if glyph.index > local { break; }
                x_origin = glyph.position.x;
                wrap += 1;
            }
            let left = layout.bounds().left() + line.unwrapped_layout.x_for_index(local) - x_origin;
            let right = layout.bounds().left()
                + line.unwrapped_layout.x_for_index((end - byte_origin).min(line.len())) - x_origin;
            let top = y + height * wrap as f32;
            return (right > left).then(|| Bounds::from_corners(gpui::point(left, top), gpui::point(right, top + height)));
        }
        byte_origin += line.len() + 1;
        y += line.size(height).height;
    }
    None
}
fn paint_selection(layout: &TextLayout, range: Range<usize>, color: gpui::Hsla, window: &mut Window) {
    let (Some(start), Some(end)) = (layout.position_for_index(range.start), layout.position_for_index(range.end)) else { return; };
    let height = layout.line_height();
    if height <= px(0.) { return; }
    let mut y = start.y;
    while y <= end.y {
        let left = if y == start.y { start.x } else { layout.bounds().left() };
        let right = if y == end.y { end.x } else { layout.bounds().right() };
        if right > left {
            window.paint_quad(gpui::fill(Bounds::from_corners(gpui::point(left, y), gpui::point(right, y + height)), color));
        }
        y += height;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn syntax_and_fade_clone_projection_keeps_utf8_boundaries_and_bold() {
        let base = vec![(0..7, HighlightStyle { font_weight: Some(gpui::FontWeight::BOLD), ..Default::default() })];
        let fade = vec![(3..7, HighlightStyle { fade_out: Some(0.5), ..Default::default() })];
        let projection = merge_styles(7, &base, &fade);
        assert_eq!(projection.len(), 2);
        assert_eq!(projection[0].0, 0..3); assert_eq!(projection[1].0, 3..7);
        assert_eq!(projection[1].1.font_weight, Some(gpui::FontWeight::BOLD));
        assert_eq!(projection[1].1.fade_out, Some(0.5));
        assert_eq!(base[0].1.fade_out, None);
    }
    #[test]
    fn paint_receipt_is_required_and_append_preserves_prefix() {
        let mut state = CharacterReveal::new("中a", false, 0);
        state.receipt = Some(OpaqueMeasureReceipt { revision: state.revision, visible: vec![0, 1], incomplete: false });
        assert!(state.visible_pending());
        assert!(state.advance(0, 0));
        assert!(state.visible_pending()); // Admission alone carries no paint receipt.
        state.characters[0].committed = true;
        let start = state.characters[0].admitted;
        state.update("中ab", false, 12);
        assert_eq!(state.characters[0].admitted, start);
        assert!(state.characters[0].committed);
        assert_eq!(state.characters[2].admitted, None);
    }
    #[test]
    fn offscreen_receipt_does_not_block_and_completed_prefix_stays_static() {
        let mut state = CharacterReveal::new("abc", false, 0);
        assert!(state.visible_pending());
        state.receipt = Some(OpaqueMeasureReceipt { revision: state.revision, visible: vec![], incomplete: false });
        assert!(!state.visible_pending());
        state.finish();
        assert!(state.highlights(0).is_empty());
        state.update("abcd", true, 1000);
        assert!(state.characters[..3].iter().all(|ch| ch.complete));
        assert!(!state.characters[3].complete);
        assert!(state.characters[3].live);
        assert_eq!(state.highlights(1000)[0].0, 3..4);
    }
    #[test]
    fn actual_line_start_and_frame_budget_preserve_pending_tail() {
        let mut state = CharacterReveal::new(&"a".repeat(FRAME_BUDGET + 1), false, 0);
        state.receipt = Some(OpaqueMeasureReceipt { revision: state.revision,
            visible: (0..=FRAME_BUDGET).collect(), incomplete: false });
        assert!(state.advance(10, 50));
        assert_eq!(state.characters[0].admitted, Some(50_000));
        assert_eq!(state.characters[FRAME_BUDGET].admitted, None);
        assert!(state.visible_pending());
    }
    #[test]
    fn replacement_retires_only_its_own_receipt_and_wait_counts_toward_cap() {
        let mut state = CharacterReveal::new("abc", false, 0);
        state.receipt = Some(OpaqueMeasureReceipt { revision: state.revision, visible: vec![0, 1, 2], incomplete: false });
        state.advance(1000, 0);
        assert!(state.characters.iter().all(|ch| ch.admitted == Some(1_000_000)));
        state.update("x", false, 1001);
        assert!(state.receipt.is_none());
        assert!(state.characters.iter().all(|ch| ch.admitted.is_none()));
    }
}
