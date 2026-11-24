//! Paint-qualified reveal for the same StyledText that measures the row.
use gpui::{App, Bounds, Element, ElementId, GlobalElementId, HighlightStyle, InspectorElementId,
    IntoElement, LayoutId, Pixels, SharedString, StyledText, Window, point, px};
use std::{cell::RefCell, ops::Range, rc::Rc};
use super::native_chat_selection::{SelectionLeaf, VisibleText};
use gpui_base::TextSelectionHandle;

pub(super) type Styles = Vec<(Range<usize>, HighlightStyle)>;
pub(super) type Leaf = Rc<RefCell<Reveal>>;

#[derive(Default)]
pub(super) struct Reveal {
    /// Bytes beyond this cursor are laid out as transparent text.
    cursor: usize,
    active: Vec<(Range<usize>, f64, f64)>, // byte range, start, duration (seconds)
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

    fn advance(&mut self, text: &str, visible: Range<usize>, now: f64, tail: &mut f64,
        budget: &mut usize, live: bool, painted_at: f64,
    ) -> bool {
        self.expire(now);
        for (range, start, _) in &self.active {
            if overlaps(range, &visible) { *tail = tail.max(*start); }
        }
        let (spacing, duration) = if live { (0.0024, 0.440) } else { (0.0012, 0.220) };
        // When the reader scrolls into a long block, skip unadmitted bytes above
        // the clip. A clipped prefix must not hold up the visible transcript.
        self.cursor = self.cursor.max(visible.start);
        let start = self.cursor;
        for (offset, ch) in text[start..visible.end.max(start)].char_indices() {
            if *budget == 0 || self.active.len() == 256 || *tail >= now + 0.060 { break; }
            let end = start + offset + ch.len_utf8();
            self.active.push((self.cursor..end, *tail, duration));
            self.cursor = end;
            *tail += spacing;
            *budget -= 1;
        }
        self.cursor < visible.end || self.active.iter().any(|(range, start, _)| {
            overlaps(range, &visible) && *start >= painted_at
        })
    }

    fn expire(&mut self, now: f64) {
        self.active.retain(|(_, start, duration)| now < start + duration);
    }

    pub(super) fn pending(&mut self, len: usize, now: f64) -> bool {
        self.expire(now);
        self.cursor < len || !self.active.is_empty()
    }

    fn revealed_end(&self, now: f64) -> usize {
        self.active.iter().find(|(_, start, duration)| {
            let opacity = ((now - start) / duration).clamp(0., 1.) as f32;
            1. - opacity == 1.
        }).map_or(self.cursor, |(range, _, _)| range.start)
    }

    fn project(&self, text: &str, base: &Styles, now: f64) -> Styles {
        let fades = self.active.iter().filter_map(|(range, start, duration)| {
            let opacity = ((now - start) / duration).clamp(0., 1.) as f32;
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
                    style.background_color = style.background_color.map(|c| c.opacity(*opacity));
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
    painted_at: f64,
}

#[derive(Clone, Default)]
pub(super) struct PaintReceipts(Rc<RefCell<Vec<Receipt>>>);

impl PaintReceipts {
    pub(super) fn pending(&self) -> bool { !self.0.borrow().is_empty() }
    pub(super) fn clear(&self) { self.0.borrow_mut().clear(); }
    pub(super) fn advance(&self, now: f64) {
        let mut budget = 64;
        let mut tail = now;
        let mut waiting = false;
        // Leaf advancement only updates reveal state. Drain in paint order
        // and retain the empty buffer for the next paint.
        for receipt in self.0.borrow_mut().drain(..) {
            let mut leaf = receipt.state.borrow_mut();
            // Continue existing fades even when an earlier leaf is taking its
            // turn. Only *new* admissions are serialized in paint order.
            if waiting { budget = 0; }
            waiting |= leaf.advance(&receipt.text, receipt.visible, now, &mut tail, &mut budget,
                receipt.live, receipt.painted_at);
        }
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
}

impl MeasuredText {
    pub(super) fn new(text: SharedString, base: &Styles, state: Leaf, receipts: PaintReceipts,
        now: f64, live: bool, selection: Option<SelectionLeaf>,
    ) -> Self {
        let styles = state.borrow().project(&text, base, now);
        let revealed = state.borrow().revealed_end(now).min(text.len());
        Self { styled: StyledText::new(text.clone()).with_highlights(styles), text, state, receipts, live, now, selection, revealed }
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
    fn selection_stops_at_the_first_fully_transparent_scalar() {
        let reveal = Reveal { cursor: "a中b".len(), active: vec![(1..4, 1., 0.5), (4..5, 1.25, 0.5)] };
        assert_eq!(reveal.revealed_end(1.), 1);
        assert_eq!(reveal.revealed_end(1.25), 4);
        assert_eq!(reveal.revealed_end(1.5), 5);
    }

    #[test]
    fn utf8_suffix_preserves_original_fade_and_font_metrics() {
        let mut reveal = Reveal::settled("中".len());
        assert!(reveal.advance("中🌱ab", 0..9, 1., &mut 1., &mut 1, true, 0.99));
        assert_eq!(reveal.active[0], (3..7, 1., 0.440));
        reveal.advance("中🌱abc", 0..10, 1.1, &mut 1.1, &mut 1, false, 1.);
        assert_eq!(reveal.active[0], (3..7, 1., 0.440));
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
    fn only_painted_leaves_enter_the_shared_queue_in_order() {
        let receipts = PaintReceipts::default();
        let first = Leaf::default();
        let second = Leaf::default();
        let submit = |state: &Leaf, painted_at| receipts.0.borrow_mut().push(Receipt {
            state: state.clone(), text: "x".into(), visible: 0..1, live: false, painted_at,
        });
        receipts.advance(0.);
        assert_eq!(first.borrow().cursor, 0);
        submit(&first, 0.);
        submit(&second, 0.);
        receipts.advance(0.016);
        assert_eq!(first.borrow().cursor, 1);
        assert_eq!(second.borrow().cursor, 0);
        submit(&first, 0.032);
        submit(&second, 0.032);
        receipts.advance(0.048);
        assert_eq!(second.borrow().cursor, 1);
    }
}
