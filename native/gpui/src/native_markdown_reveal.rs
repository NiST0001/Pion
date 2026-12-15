//! Paint-qualified reveal for the same StyledText that measures the row.
use gpui::{AnyElement, App, Bounds, Element, ElementId, GlobalElementId, HighlightStyle, InspectorElementId,
    IntoElement, LayoutId, Pixels, SharedString, StyledText, TextAlign, TextLayout, Window, WrappedLineLayout, point, px};
use std::{cell::RefCell, ops::Range, rc::Rc};
use super::native_chat_selection::{SelectionLeaf, VisibleText};
use crate::controls::content_glass::{SurfaceLevel, register};
use gpui_base::TextSelectionHandle;

pub(super) type Styles = Vec<(Range<usize>, HighlightStyle)>;
pub(super) type Leaf = Rc<RefCell<Reveal>>;
/// Sorted, disjoint UTF-8 ranges in the rendered label, independent of styling and links.
pub(super) type InlineCodeRanges = Rc<[Range<usize>]>;

// Budgets count independent fades, not UTF-8 bytes or styled fragments.
const FRAME_BUDGET: usize = 64;
const LEAF_ACTIVE_LIMIT: usize = 256;
const HISTORY_STEPS: usize = 16;
// A little more than one 60 Hz frame, with room for about 60 history starts.
const LOOKAHEAD: f64 = 0.024;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Cadence {
    spacing: f64, // seconds between fade starts
}

impl Cadence {
    const HISTORY: Self = Self { spacing: 0.0004 };
    const LIVE: Self = Self { spacing: 2. * Self::HISTORY.spacing };

    fn duration(self) -> f64 {
        // Keep the steady fading window about the same size in both modes.
        180. * self.spacing
    }

    fn opacity(self, start: f64, now: f64) -> f32 {
        ((now - start) / self.duration()).clamp(0., 1.) as f32
    }
}

#[derive(Default)]
pub(super) struct Reveal {
    /// Bytes beyond this cursor are laid out as transparent text.
    cursor: usize,
    active: Vec<(Range<usize>, f64, Cadence)>, // byte range, start (seconds), captured cadence
}

impl Reveal {
    pub(super) fn settled(len: usize) -> Self {
        Self { cursor: len, ..Self::default() }
    }

    pub(super) fn finish(&mut self, len: usize) {
        self.cursor = len;
        self.active.clear();
    }

    fn needs_paint(&self, visible: &Range<usize>) -> bool {
        self.cursor < visible.end || self.active.iter().any(|(range, _, _)| overlaps(range, visible))
    }

    /// Returns whether this leaf still blocks new admissions in later leaves.
    fn advance(&mut self, text: &str, visible: Range<usize>, now: f64, tail: &mut f64,
        budget: &mut usize, live: bool, painted_at: f64,
    ) -> bool {
        let mut waiting = false;
        self.active.retain(|(range, start, cadence)| {
            let active = now < *start + cadence.duration();
            if overlaps(range, &visible) {
                if active { *tail = tail.max(*start + cadence.spacing); }
                // Use the opacity of the frame that actually painted, even if
                // this fade expires on the current tick. A start at painted_at
                // (or one still rounded to full transparency) hasn't drawn ink.
                if !waiting { waiting = 1. - cadence.opacity(*start, painted_at) == 1.; }
            }
            active
        });
        let cadence = if live { Cadence::LIVE } else { Cadence::HISTORY };
        // When the reader scrolls into a long block, skip unadmitted bytes above
        // the clip. A clipped prefix must not hold up the visible transcript.
        self.cursor = self.cursor.max(visible.start);
        let start = self.cursor;
        if start >= visible.end { return waiting; }
        // History can count the frame since its visible paint. Live additions
        // still start on this tick and retain their individual scalar fades.
        *tail = tail.max(if live { now } else { painted_at });
        let mut chars = text[start..visible.end].chars();
        // Keep short labels staggered; share one fade across at most four
        // scalars on a full page without growing the frame's highlight list.
        let stride = if live { 1 } else {
            chars.clone().take(4 * HISTORY_STEPS).count().div_ceil(HISTORY_STEPS)
        };
        while self.cursor < visible.end && *budget > 0 && self.active.len() < LEAF_ACTIVE_LIMIT
            && *tail < now + LOOKAHEAD
        {
            let _ = chars.nth(stride - 1);
            let end = visible.end - chars.as_str().len();
            self.active.push((self.cursor..end, *tail, cadence));
            self.cursor = end;
            *tail += cadence.spacing;
            *budget -= 1;
        }
        // Bytes scheduled here weren't in the paint that produced the receipt.
        waiting || self.cursor != start || self.cursor < visible.end
    }

    fn expire(&mut self, now: f64) {
        self.active.retain(|(_, start, cadence)| now < start + cadence.duration());
    }

    pub(super) fn pending(&mut self, len: usize, now: f64) -> bool {
        self.expire(now);
        self.cursor < len || !self.active.is_empty()
    }

    pub(super) fn revealed_end(&self, now: f64) -> usize {
        self.active.iter().find(|(_, start, cadence)| {
            1. - cadence.opacity(*start, now) == 1.
        }).map_or(self.cursor, |(range, _, _)| range.start)
    }

    fn project(&self, text: &str, base: &Styles, now: f64) -> Styles {
        let fades = self.active.iter().filter_map(|(range, start, cadence)| {
            let opacity = cadence.opacity(*start, now);
            (opacity < 1.).then(|| (range.clone(), opacity))
        }).chain((self.cursor < text.len()).then(|| (self.cursor..text.len(), 0.)));
        // Both streams are disjoint and sorted. Compose at their byte boundaries
        // without changing font metrics or mutating the cached base styles.
        let mut fades = fades.peekable();
        if fades.peek().is_none() { return base.clone(); }
        let mut result = Vec::new();
        let (mut i, mut at) = (0, 0);
        while at < text.len() {
            let (mut next, mut style) = (text.len(), HighlightStyle::default());
            if let Some((range, base_style)) = base.get(i) {
                if range.start <= at { style = *base_style; next = range.end; }
                else { next = range.start; }
            }
            if let Some((range, opacity)) = fades.peek() {
                if range.start <= at {
                    next = next.min(range.end);
                    style.fade_out = Some(1. - opacity);
                    // GPUI fade_out applies to foreground only.
                    for color in [style.underline.as_mut().map(|s| &mut s.color),
                        style.strikethrough.as_mut().map(|s| &mut s.color)].into_iter().flatten() {
                        if let Some(ink) = color { *ink = ink.opacity(*opacity); }
                    }
                } else { next = next.min(range.start); }
            }
            if style != HighlightStyle::default() { result.push((at..next, style)); }
            at = next;
            if base.get(i).is_some_and(|(r, _)| r.end == at) { i += 1; }
            if fades.peek().is_some_and(|(r, _)| r.end == at) { fades.next(); }
        }
        result
    }
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool { a.start < b.end && b.start < a.end }

struct Receipt {
    state: Leaf,
    text: SharedString,
    visible: Range<usize>,
    live: bool,
    painted_at: f64, // host time used to project the styles that were painted
}

#[derive(Clone, Default)]
pub(super) struct PaintReceipts(Rc<RefCell<Vec<Receipt>>>);

impl PaintReceipts {
    pub(super) fn pending(&self) -> bool { !self.0.borrow().is_empty() }
    pub(super) fn clear(&self) { self.0.borrow_mut().clear(); }
    pub(super) fn advance(&self, now: f64) {
        let mut budget = FRAME_BUDGET;
        let mut tail = now - LOOKAHEAD;
        // Only new admissions wait for the preceding visible prefix to paint
        // with ink. Drain stale receipts so the next paint can recheck the clip.
        // Later leaves still project and expire fades on the host clock.
        for receipt in self.0.borrow_mut().drain(..) {
            let mut leaf = receipt.state.borrow_mut();
            if leaf.advance(&receipt.text, receipt.visible, now, &mut tail, &mut budget,
                receipt.live, receipt.painted_at) || budget == 0
            {
                break;
            }
        }
    }
}

fn publish_inline_code(layout: &TextLayout, code: &[Range<usize>], text_len: usize, revealed: usize, window: &Window) {
    let Some(first) = code.first().filter(|first| first.start < revealed) else { return; };
    let bounds = layout.bounds();
    let height = layout.line_height();
    let clip = window.content_mask().bounds.intersect(&Bounds::new(point(px(0.), px(0.)), window.viewport_size()));
    if layout.len() != text_len || height <= px(0.) || !clip.intersects(&bounds)
        || clip.size.width <= px(0.) || clip.size.height <= px(0.) { return; }
    let align = window.text_style().text_align;
    let end = revealed.min(code.last().unwrap().end);
    let (mut base, mut top) = (0, bounds.top());
    for line in layout.line_layouts() {
        if base >= end || top >= clip.bottom() { break; }
        let line_end = base + line.len();
        let bottom = top + line.size(height).height;
        if line_end > first.start && bottom > clip.top() {
            let spans = &code[code.partition_point(|span| span.end <= base)..
                code.partition_point(|span| span.start < line_end.min(revealed))];
            if !spans.is_empty() {
                inline_code_line(&line, base, top, height, bounds, align, clip, spans, revealed, |rect| {
                    // Keep the actual surface shape; the collector records its mask separately.
                    register(rect, SurfaceLevel::Raised, 4., window);
                });
            }
        }
        // GPUI's wrapped lines exclude the logical newline from their UTF-8 length.
        base = line_end + 1;
        top = bottom;
    }
}

fn inline_code_line(line: &WrappedLineLayout, base: usize, mut top: Pixels, height: Pixels,
    bounds: Bounds<Pixels>, align: TextAlign, clip: Bounds<Pixels>, code: &[Range<usize>], revealed: usize,
    mut publish: impl FnMut(Bounds<Pixels>),
) {
    let runs = line.runs();
    let row_ends = line.wrap_boundaries().iter().map(|edge| {
        (edge.run_ix, edge.glyph_ix, runs[edge.run_ix].glyphs[edge.glyph_ix].position.x)
    }).chain([(runs.len(), 0, line.unwrapped_layout.width)]);
    let (mut start_run, mut start_glyph, mut start_x) = (0, 0, px(0.));
    let inset = px(1.).min(height / 4.);
    for (end_run, end_glyph, end_x) in row_ends {
        let bottom = top + height;
        if top >= clip.bottom() { break; }
        if bottom > clip.top() {
            let width = end_x - start_x;
            let left = bounds.left() + match align {
                TextAlign::Left => px(0.),
                TextAlign::Center => (bounds.size.width - width) / 2.,
                TextAlign::Right => bounds.size.width - width,
            };
            // Visit the measured glyphs in their visual row order. A soft wrap
            // ends at the next row's wrap boundary X, not at its caret position.
            // Use the glyph's UTF-8 cluster index, including fallback-font runs.
            let glyphs = (start_run..runs.len().min(end_run + 1)).flat_map(|run_ix| {
                let glyphs = &runs[run_ix].glyphs;
                let start = if run_ix == start_run { start_glyph } else { 0 };
                let end = if run_ix == end_run { end_glyph } else { glyphs.len() };
                glyphs[start..end].iter()
            });
            let mut span = None;
            let mut segment_x = start_x;
            for (x, next_span) in glyphs.map(|glyph| {
                let index = base + glyph.index;
                let next = if index < revealed {
                    let i = code.partition_point(|range| range.end <= index);
                    code.get(i).filter(|range| range.contains(&index)).map(|_| i)
                } else { None };
                (glyph.position.x, next)
            }).chain([(end_x, None)]) {
                if next_span == span { continue; }
                if span.is_some() && x > segment_x {
                    let rect = Bounds::from_corners(
                        point(left + segment_x - start_x, top + inset),
                        point(left + x - start_x, bottom - inset),
                    );
                    if rect.intersects(&clip) { publish(rect); }
                }
                span = next_span;
                segment_x = x;
            }
        }
        (start_run, start_glyph, start_x) = (end_run, end_glyph, end_x);
        top = bottom;
    }
}

/// A settled label keeps its existing layout node and input/selection owner.
pub(super) struct InlineCodeLabel {
    label: AnyElement,
    layout: TextLayout,
    text_len: usize,
    code: InlineCodeRanges,
}

impl InlineCodeLabel {
    pub(super) fn new(label: AnyElement, layout: TextLayout, text_len: usize, code: InlineCodeRanges) -> Self {
        Self { label, layout, text_len, code }
    }
}

impl IntoElement for InlineCodeLabel {
    type Element = Self;
    fn into_element(self) -> Self { self }
}

impl Element for InlineCodeLabel {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>,
        window: &mut Window, cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.label.request_layout(window, cx), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>,
        _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App,
    ) {
        self.label.prepaint(window, cx);
        publish_inline_code(&self.layout, &self.code, self.text_len, self.text_len, window);
    }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>,
        _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App,
    ) {
        self.label.paint(window, cx);
    }
}

pub(super) struct MeasuredText {
    text: SharedString,
    styled: StyledText,
    state: Leaf,
    receipts: PaintReceipts,
    live: bool,
    now: f64,
    selection: Option<SelectionLeaf>,
    revealed: usize,
    inline_code: Option<InlineCodeRanges>,
}

impl MeasuredText {
    pub(super) fn new(text: SharedString, base: &Styles, state: Leaf, receipts: PaintReceipts,
        now: f64, live: bool, selection: Option<SelectionLeaf>,
    ) -> Self {
        let styles = state.borrow().project(&text, base, now);
        let revealed = state.borrow().revealed_end(now).min(text.len());
        Self { styled: StyledText::new(text.clone()).with_highlights(styles), text, state, receipts, live, now, selection, revealed, inline_code: None }
    }

    pub(super) fn with_inline_code(mut self, code: Option<InlineCodeRanges>) -> Self {
        self.inline_code = code;
        self
    }
}

impl IntoElement for MeasuredText {
    type Element = Self;
    fn into_element(self) -> Self { self }
}

impl Element for MeasuredText {
    type RequestLayoutState = Option<TextSelectionHandle>;
    type PrepaintState = (Option<Range<usize>>, Option<VisibleText>);
    fn id(&self) -> Option<ElementId> { self.selection.as_ref().map(SelectionLeaf::id) }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(&mut self, id: Option<&GlobalElementId>, inspector: Option<&InspectorElementId>,
        window: &mut Window, cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let (layout, ()) = self.styled.request_layout(id, inspector, window, cx);
        (layout, self.selection.as_ref().map(|selection| selection.layout(id, window, cx)))
    }
    fn prepaint(&mut self, id: Option<&GlobalElementId>, inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>, handle: &mut Self::RequestLayoutState, window: &mut Window, cx: &mut App,
    ) -> Self::PrepaintState {
        self.styled.prepaint(id, inspector, bounds, &mut (), window, cx);
        let layout = self.styled.layout();
        if let Some(code) = &self.inline_code {
            // Same projected nontransparent prefix as selection, not the scheduled cursor.
            publish_inline_code(layout, code, self.text.len(), self.revealed, window);
        }
        let selection = self.selection.as_ref().zip(handle.as_ref()).map(|(selection, handle)|
            selection.prepaint(handle, layout, &self.text, self.revealed, window, cx));
        if !self.state.borrow().needs_paint(&(0..self.text.len())) { return (None, selection); }
        let bounds = layout.bounds();
        let clip = bounds.intersect(&window.content_mask().bounds);
        if clip.size.width <= px(0.) || clip.size.height <= px(0.) { return (None, selection); }
        let index = |x, y| layout.index_for_position(point(x, y)).unwrap_or_else(|i| i).min(self.text.len());
        // Probe at the actual clip boundaries. Include the final intersecting
        // line, even when the clip ends partway through its line height.
        let first = if clip.top() == bounds.top() { 0 } else { index(bounds.left() - px(1.), (clip.top() + px(0.001)).min(clip.bottom())) };
        let last = if clip.bottom() == bounds.bottom() { self.text.len() }
            else { index(bounds.right() + px(1.), clip.bottom() - px(0.001)) };
        let visible = self.text.floor_char_boundary(first)..self.text.ceil_char_boundary(last);
        ((visible.start < visible.end && self.state.borrow().needs_paint(&visible)).then_some(visible), selection)
    }
    fn paint(&mut self, id: Option<&GlobalElementId>, inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>, handle: &mut Self::RequestLayoutState, (visible, geometry): &mut Self::PrepaintState,
        window: &mut Window, cx: &mut App,
    ) {
        if let Some(((selection, handle), geometry)) = self.selection.as_ref().zip(handle.as_ref()).zip(geometry.take()) {
            selection.paint(handle, self.styled.layout(), &self.text, self.revealed, geometry, window, cx);
        }
        self.styled.paint(id, inspector, bounds, &mut (), &mut (), window, cx);
        if let Some(visible) = visible.take() {
            self.receipts.0.borrow_mut().push(Receipt {
                state: self.state.clone(), text: self.text.clone(), visible, live: self.live, painted_at: self.now,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_code_splits_at_wrap_and_stops_at_the_ink_prefix_and_clip() {
        use gpui::{FontId, GlyphId, LineLayout, ShapedGlyph, ShapedRun, WrapBoundary};
        use std::sync::Arc;

        let text = "a中🌱b z";
        let glyphs = [(0, 0.), (1, 5.), (4, 15.), (8, 25.), (9, 30.), (10, 34.)]
            .map(|(index, x)| ShapedGlyph { id: GlyphId(0), position: point(px(x), px(0.)), index, is_emoji: index == 4 });
        let line = WrappedLineLayout {
            unwrapped_layout: Arc::new(LineLayout {
                width: px(40.), len: text.len(), runs: vec![ShapedRun { font_id: FontId(0), glyphs: glyphs.into() }],
                ..Default::default()
            }),
            wrap_boundaries: [WrapBoundary { run_ix: 0, glyph_ix: 2 }].into_iter().collect(),
            wrap_width: Some(px(25.)),
        };
        let bounds = Bounds::from_corners(point(px(10.), px(20.)), point(px(35.), px(60.)));
        let rects = |revealed, clip| {
            let mut rects = Vec::new();
            inline_code_line(&line, 0, bounds.top(), px(20.), bounds, TextAlign::Left, clip, &[1..9, 10..11], revealed,
                |rect| rects.push((rect.left(), rect.right(), rect.top())));
            rects
        };
        let reveal = Reveal { cursor: 9, active: vec![(4..8, 1., Cadence::LIVE), (8..9, 1.01, Cadence::LIVE)] };
        assert!(rects(1, bounds).is_empty());
        assert_eq!(rects(reveal.revealed_end(1.), bounds), [(px(15.), px(25.), px(21.))]);
        assert_eq!(rects(reveal.revealed_end(1.005), bounds), [(px(15.), px(25.), px(21.)), (px(10.), px(20.), px(41.))]);
        let clip = Bounds::from_corners(point(px(19.), px(45.)), point(px(35.), px(60.)));
        assert_eq!(rects(reveal.revealed_end(1.005), clip), [(px(10.), px(20.), px(41.))]);
        let outside = Bounds::from_corners(point(px(20.), px(45.)), point(px(35.), px(60.)));
        assert!(rects(reveal.revealed_end(1.005), outside).is_empty());
    }

    #[test]
    fn history_and_live_use_the_same_fade_window_in_runs() {
        assert_eq!(Cadence::HISTORY.spacing, 0.0004);
        assert_eq!(Cadence::LIVE.spacing, 0.0008);
        assert!((Cadence::HISTORY.duration() - 0.072).abs() < f64::EPSILON);
        assert!((Cadence::LIVE.duration() - 0.144).abs() < f64::EPSILON);
    }

    #[test]
    fn selection_stops_at_the_first_fully_transparent_scalar() {
        let reveal = Reveal { cursor: "a中b".len(), active: vec![(1..4, 1., Cadence::LIVE), (4..5, 1.125, Cadence::LIVE)] };
        assert_eq!(reveal.revealed_end(1.), 1);
        assert_eq!(reveal.revealed_end(1.125), 4);
        assert_eq!(reveal.revealed_end(1.25), 5);
    }

    #[test]
    fn utf8_suffix_preserves_original_fade_and_font_metrics() {
        let mut reveal = Reveal::settled("中".len());
        assert!(reveal.advance("中🌱ab", 0..9, 1., &mut 1., &mut 1, true, 0.99));
        assert_eq!(reveal.active[0], (3..7, 1., Cadence::LIVE));
        reveal.advance("中🌱abc", 0..10, 1.1, &mut 1.1, &mut 1, false, 1.);
        assert_eq!(reveal.active[0], (3..7, 1., Cadence::LIVE));
        let base = vec![(0..10, HighlightStyle { font_weight: Some(gpui::FontWeight::BOLD), ..Default::default() })];
        let projected = reveal.project("中🌱abc", &base, 1.1);
        assert_eq!(projected[0].0, 0..3);
        assert_eq!(projected.last().unwrap().0, 8..10);
        assert_eq!(projected.last().unwrap().1.fade_out, Some(1.));
        assert!(projected.iter().all(|(_, style)| style.font_weight == base[0].1.font_weight));
        reveal.finish(10);
        assert_eq!(reveal.project("中🌱abc", &base, 1.1), base);
    }

    #[test]
    fn long_visible_suffix_keeps_up_with_the_cadence_under_fixed_caps() {
        let receipts = PaintReceipts::default();
        let text: SharedString = "中".repeat(1600).into();
        let visible = 300..text.len();
        for (live, frames, min_scalars) in [(false, 12, 1500), (true, 30, 600)] {
            let state = Leaf::default();
            let mut previous = visible.start;
            for frame in 0..=frames {
                let painted_at = f64::from(frame) / 60.;
                let now = f64::from(frame + 1) / 60.;
                receipts.0.borrow_mut().push(Receipt {
                    state: state.clone(), text: text.clone(), visible: visible.clone(), live, painted_at,
                });
                receipts.advance(now);
                let leaf = state.borrow();
                assert!(leaf.cursor <= visible.end && text.is_char_boundary(leaf.cursor));
                let stride = if live { 1 } else { 4 };
                assert!((leaf.cursor - previous) / 3 <= FRAME_BUDGET * stride);
                assert!(leaf.active.iter().all(|(range, _, _)| text[range.clone()].chars().count() <= stride));
                assert!(leaf.active.iter().filter(|(range, _, _)| range.start >= previous).count() <= FRAME_BUDGET);
                assert!(leaf.active.len() <= LEAF_ACTIVE_LIMIT);
                assert!(leaf.active.iter().all(|(range, start, _)| range.start >= visible.start && *start < now + LOOKAHEAD));
                previous = leaf.cursor;
            }
            assert!((previous - visible.start) / 3 >= min_scalars);
            if !live { assert_eq!(state.borrow().revealed_end(0.2), visible.end); }
        }
    }

    #[test]
    fn next_leaf_waits_for_ink_in_a_paint_receipt() {
        let receipts = PaintReceipts::default();
        let first = Leaf::default();
        let second = Leaf::default();
        let paint = |painted_at| receipts.0.borrow_mut().extend([
            Receipt { state: first.clone(), text: "a".into(), visible: 0..1, live: false, painted_at },
            Receipt { state: second.clone(), text: "中".into(), visible: 0..3, live: true, painted_at },
        ]);
        receipts.advance(0.);
        assert_eq!(first.borrow().cursor, 0);
        paint(0.016);
        receipts.advance(0.016);
        assert_eq!(first.borrow().cursor, 1);
        assert_eq!(second.borrow().cursor, 0);
        assert!(!receipts.pending());

        // The scheduled start has arrived, but this paint is still transparent.
        assert_eq!(first.borrow().revealed_end(0.016), 0);
        paint(0.016);
        receipts.advance(0.032);
        assert_eq!(second.borrow().cursor, 0);

        assert_eq!(first.borrow().revealed_end(0.032), 1);
        paint(0.032);
        receipts.advance(0.048);
        assert!(!first.borrow().active.is_empty()); // no need to wait for full opacity
        assert_eq!(second.borrow().active[0], (0..3, 0.048, Cadence::LIVE));
    }

    #[test]
    fn expanded_clip_rechecks_the_visible_prefix_before_releasing_the_next_leaf() {
        let receipts = PaintReceipts::default();
        let first = Leaf::default();
        let second = Leaf::default();
        let paint = |end, painted_at| receipts.0.borrow_mut().extend([
            Receipt { state: first.clone(), text: "a中🌱z".into(), visible: 0..end, live: false, painted_at },
            Receipt { state: second.clone(), text: "b".into(), visible: 0..1, live: false, painted_at },
        ]);
        paint(1, 0.);
        receipts.advance(0.016);
        assert_eq!(first.borrow().cursor, 1);
        assert_eq!(second.borrow().cursor, 0);

        // The first character painted with ink, but the expanded clip exposes
        // two more scalars. The trailing z remains outside the clip.
        assert_eq!(first.borrow().revealed_end(0.032), 1);
        paint(8, 0.048);
        receipts.advance(0.048);
        assert_eq!(first.borrow().cursor, 8);
        assert_eq!(second.borrow().cursor, 0);

        let between_starts = 0.048 + Cadence::HISTORY.spacing / 2.;
        assert_eq!(first.borrow().revealed_end(between_starts), 4);
        paint(8, between_starts);
        receipts.advance(0.064);
        assert_eq!(second.borrow().cursor, 0);

        assert_eq!(first.borrow().revealed_end(0.064), 8);
        paint(8, 0.064);
        receipts.advance(0.080);
        assert_eq!(first.borrow().cursor, 8);
        assert_eq!(second.borrow().active[0], (0..1, 0.064, Cadence::HISTORY));
    }
}
