//! GPUI Base's native selection adapter over the transcript's painted text.
use gpui::{App, Bounds, ClipboardItem, Element, ElementId, FocusHandle, GlobalElementId,
    HitboxBehavior, InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, StyledText, TextLayout, Window, point, px};
use gpui_base::{GlobalState, TextSelection, TextSelectionHandle, TextSelectionRegistration,
    TextSelectionRun, TextSelectionScopeId};
use std::{cell::{Cell, RefCell}, ops::Range, rc::Rc};

type InputGate = Rc<dyn Fn(&mut Window, &mut App) -> bool>;

#[derive(Default)]
struct Gesture {
    down: Option<(MouseButton, Point<Pixels>)>,
    moved: bool,
}

#[derive(Clone)]
pub(super) struct TranscriptSelection {
    pub(super) marks: Option<Rc<RefCell<super::keyword::Marks>>>,
    scope: TextSelectionScopeId,
    focus: FocusHandle,
    current: Rc<dyn Fn() -> bool>,
    composing: InputGate,
    copying: Rc<Cell<bool>>,
    gesture: Rc<RefCell<Gesture>>,
}

impl TranscriptSelection {
    pub(super) fn new(scope: TextSelectionScopeId, focus: FocusHandle,
        current: impl Fn() -> bool + 'static, composing: InputGate,
    ) -> Self {
        Self { marks: None, scope, focus, current: Rc::new(current), composing, copying: Rc::default(), gesture: Rc::default() }
    }

    pub(super) fn for_frame(&self, current: impl Fn() -> bool + 'static) -> Self {
        Self { current: Rc::new(current), ..self.clone() }
    }

    fn admitted(&self, window: &Window, cx: &App) -> bool {
        (self.current)() && window.is_visible() && window.is_window_active() && !cx.has_active_drag()
    }

    pub(super) fn copy(&self, window: &mut Window, cx: &mut App) -> bool {
        if !self.admitted(window, cx) || !self.focus.is_focused(window) || (self.composing)(window, cx) { return false; }
        TextSelection::activate_scope(self.scope, window, cx);
        self.copying.set(true);
        let text = TextSelection::selected_text(window, cx);
        self.copying.set(false);
        if text.is_empty() { return false; }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }

    // Capture motion even outside the link's hitbox: moving away and returning
    // to the same label must still retire the click. Keep the up receipt for on_click.
    pub(super) fn watch_pointer(&self, window: &mut Window) {
        let gesture = self.gesture.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, _, _| {
            if phase.capture() {
                *gesture.borrow_mut() = Gesture { down: Some((event.button, event.position)), moved: false };
            }
        });
        let gesture = self.gesture.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
            if phase.capture() {
                let mut gesture = gesture.borrow_mut();
                if let Some((button, down)) = gesture.down {
                    gesture.moved |= cx.has_active_drag() || (event.pressed_button == Some(button) && moved(down, event.position));
                }
            }
        });
        let gesture = self.gesture.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase.capture() {
                let mut gesture = gesture.borrow_mut();
                if let Some((_, down)) = gesture.down.filter(|(button, _)| *button == event.button) {
                    gesture.moved |= cx.has_active_drag() || moved(down, event.position);
                    gesture.down = None;
                }
            }
        });
    }

    pub(super) fn suppress_link(&self, click: &gpui::MouseClickEvent) -> bool {
        click.down.click_count != 1 || click.down.modifiers.shift
            || moved(click.down.position, click.up.position) || self.gesture.borrow().moved
    }
}

fn moved(start: Point<Pixels>, end: Point<Pixels>) -> bool {
    (start.x - end.x).abs() >= px(2.) || (start.y - end.y).abs() >= px(2.)
}

#[derive(Clone)]
pub(super) struct SelectionLeaf {
    owner: TranscriptSelection,
    id: SharedString,
    order: u64,
    forced: bool,
}

impl SelectionLeaf {
    pub(super) fn new(owner: TranscriptSelection, id: SharedString, order: u64, forced: bool) -> Self {
        Self { owner, id, order, forced }
    }

    pub(super) fn id(&self) -> ElementId { self.id.clone().into() }

    pub(super) fn layout(&self, id: Option<&GlobalElementId>, window: &mut Window, cx: &mut App) -> TextSelectionHandle {
        window.with_element_state(id.expect("selectable transcript leaf has an id"),
            |previous: Option<TextSelectionHandle>, window| {
                let handle = previous.unwrap_or_else(|| {
                    let handle = TextSelectionHandle::new("", cx);
                    handle.refresh_window_on_change(window, cx).detach();
                    handle
                });
                (handle.clone(), handle)
            })
    }

    pub(super) fn paint(&self, handle: &TextSelectionHandle, layout: &TextLayout, text: &SharedString,
        revealed: usize, geometry: VisibleText, window: &mut Window, cx: &mut App,
    ) {
        let VisibleText { clip, pieces, hitbox } = geometry;
        if let Some(marks) = &self.owner.marks {
            let marks = marks.borrow();
            let hits = marks.leaf(self.order);
            for piece in &pieces {
                let first = hits.partition_point(|hit| hit.end <= piece.bytes.start);
                for hit in hits[first..].iter().take_while(|hit| hit.start < piece.bytes.end) {
                    let bytes = hit.start.max(piece.bytes.start)..hit.end.min(piece.bytes.end);
                    if let Some(bounds) = piece.highlight(layout, bytes, clip) {
                        let active = marks.active() == Some(*hit);
                        let color = match (self.forced, active) {
                            (true, true) => 0x28568aff, (true, false) => 0x654c00ff,
                            (false, true) => 0xff6500d0, (false, false) => 0xffcb326e,
                        };
                        window.paint_quad(gpui::fill(bounds, gpui::rgba(color)));
                    }
                }
            }
        }
        let selected = if pieces.is_empty() {
            handle.update_runs(&[], cx);
            String::new()
        } else {
            let projection = handle.update_runs(&[TextSelectionRun::new(text.clone(), layout.clone(), clip)], cx);
            let mut selected = String::new();
            if let Some(range) = projection.ranges().first().and_then(Option::as_ref) {
                let color = if self.forced { gpui::rgb(0x28568a).into() }
                    else { gpui_base::Theme::global(cx).tokens.colors.selection };
                // Use exactly the same byte intersections for the highlight and copy.
                for piece in pieces.iter().filter(|piece| piece.bytes.start < revealed) {
                    let bytes = range.start.max(piece.bytes.start)..range.end.min(piece.bytes.end).min(revealed);
                    if bytes.is_empty() { continue; }
                    selected.push_str(&text[bytes.clone()]);
                    if let Some(bounds) = piece.highlight(layout, bytes, clip) {
                        window.paint_quad(gpui::fill(bounds, color));
                    }
                }
            }
            selected
        };
        // The Root also handles Copy. Only our focused viewport may expose this
        // selection, so a bubbled Copy from the composer cannot pick it up.
        let copying = self.owner.copying.clone();
        handle.copy_with(move |_| if copying.get() { selected.clone() } else { String::new() }, cx);
        if let Some(hitbox) = hitbox {
            let owner = self.owner.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if !phase.bubble() || event.button != MouseButton::Left || !hitbox.is_hovered(window)
                    || !pieces.iter().any(|piece| piece.bounds.contains(&event.position)) { return; }
                if event.first_mouse || !owner.admitted(window, cx) || (owner.composing)(window, cx) {
                    GlobalState::suppress_text_selection(cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                TextSelection::activate_scope(owner.scope, window, cx);
                owner.focus.focus(window, cx);
            });
        }
    }

    pub(super) fn prepaint(&self, handle: &TextSelectionHandle, layout: &TextLayout, text: &str,
        revealed: usize, window: &mut Window, cx: &mut App,
    ) -> VisibleText {
        if let Some(marks) = &self.owner.marks {
            let mut marks = marks.borrow_mut();
            if let Some(hit) = marks.active().filter(|hit| hit.order == self.order) {
                marks.line = layout.position_for_index(hit.start).map(|p| p.y);
            }
        }
        let clip = layout.bounds().intersect(&window.content_mask().bounds)
            .intersect(&Bounds::new(point(px(0.), px(0.)), window.viewport_size()));
        let pieces = if self.owner.admitted(window, cx) {
            visible_pieces(layout, text, revealed, clip)
        } else { Vec::new() };
        let hitbox = (!pieces.is_empty()).then(|| {
            let hitbox = window.insert_hitbox(clip, HitboxBehavior::Normal);
            // Anchor in the full leaf's coordinates; only the hitbox and text
            // bounds are clipped. Scrolling must not move the anchor within a leaf.
            handle.register(TextSelectionRegistration::new(hitbox.clone(), layout.bounds())
                .with_document_order(self.order).with_scope(self.owner.scope)
                .with_text_bounds(pieces.iter().map(|piece| piece.bounds).collect())
                .with_rendered_element(handle, window, cx), window, cx);
            hitbox
        });
        VisibleText { clip, pieces, hitbox }
    }
}

pub(super) struct VisibleText {
    clip: Bounds<Pixels>,
    pieces: Vec<VisiblePiece>,
    hitbox: Option<gpui::Hitbox>,
}

struct VisiblePiece {
    bytes: Range<usize>,
    bounds: Bounds<Pixels>,
    x_start: Pixels,
    x_end: Pixels,
}

impl VisiblePiece {
    fn highlight(&self, layout: &TextLayout, bytes: Range<usize>, clip: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        let left = if bytes.start == self.bytes.start { self.x_start } else { layout.position_for_index(bytes.start)?.x };
        let right = if bytes.end == self.bytes.end { self.x_end } else { layout.position_for_index(bytes.end)?.x };
        let bounds = Bounds::from_corners(point(left.min(right), self.bounds.top()), point(left.max(right), self.bounds.bottom()))
            .intersect(&clip);
        (bounds.size.width > px(0.) && bounds.size.height > px(0.)).then_some(bounds)
    }
}

// Wrap boundaries give the exact end-of-row X when the caret at that byte
// has already wrapped to the next row. Walk only rows that meet the clip.
fn visible_pieces(layout: &TextLayout, text: &str, revealed: usize, clip: Bounds<Pixels>) -> Vec<VisiblePiece> {
    let mut pieces: Vec<VisiblePiece> = Vec::new();
    let height = layout.line_height();
    if revealed == 0 || layout.len() != text.len() || height <= px(0.)
        || clip.size.width <= px(0.) || clip.size.height <= px(0.) { return pieces; }
    let (mut base, mut top) = (0, layout.bounds().top());
    for line in layout.line_layouts() {
        if base >= revealed || top >= clip.bottom() { break; }
        let bottom = top + line.size(height).height;
        if bottom > clip.top() {
            let (mut row_start, mut origin) = (0, px(0.));
            let boundaries = line.wrap_boundaries().iter().map(|edge| {
                let glyph = &line.runs()[edge.run_ix].glyphs[edge.glyph_ix];
                (glyph.index, glyph.position.x)
            }).chain(std::iter::once((line.len(), line.unwrapped_layout.x_for_index(line.len()))));
            for (row_end, end_x) in boundaries {
                if top >= clip.bottom() { break; }
                let left = layout.bounds().left();
                let end = text.floor_char_boundary((base + row_end).min(revealed));
                if top + height > clip.top() && base + row_start < end
                    && let Some(row_text) = text.get(base + row_start..end) {
                    for (offset, ch) in row_text.char_indices() {
                        let local = row_start + offset;
                        let next = local + ch.len_utf8();
                        let a = left + line.unwrapped_layout.x_for_index(local) - origin;
                        let b = left + (if next == row_end { end_x } else { line.unwrapped_layout.x_for_index(next) }) - origin;
                        if a.max(b) <= clip.left() || a.min(b) >= clip.right() { continue; }
                        if let Some(prev) = pieces.last_mut().filter(|p| p.bytes.end == base + local
                            && p.bounds.top() == top.max(clip.top()) && p.x_end == a) {
                            prev.bytes.end = base + next;
                            prev.x_end = b;
                            prev.bounds = prev.bounds.union(&Bounds::from_corners(point(a.min(b), top), point(a.max(b), top + height))).intersect(&clip);
                        } else if a != b {
                            let bounds = Bounds::from_corners(point(a.min(b), top), point(a.max(b), top + height)).intersect(&clip);
                            pieces.push(VisiblePiece { bytes: base + local..base + next, bounds, x_start: a, x_end: b });
                        }
                    }
                }
                row_start = row_end;
                origin = end_x;
                top += height;
            }
            // A logical newline belongs to the preceding visible line, not to a wrapped line.
            let newline = base + line.len();
            if newline < revealed && text.as_bytes().get(newline) == Some(&b'\n')
                && let Some(prev) = pieces.last_mut().filter(|p| p.bytes.end == newline) {
                prev.bytes.end += 1;
            }
        }
        top = bottom;
        base += line.len() + 1;
    }
    pieces
}

/// Settled text uses the same adapter as the revealing MeasuredText, without an animation receipt.
pub(super) struct SelectableLabel {
    text: SharedString,
    styled: StyledText,
    selection: SelectionLeaf,
}

impl SelectableLabel {
    pub(super) fn new(text: SharedString, styled: StyledText, selection: SelectionLeaf) -> Self {
        Self { text, styled, selection }
    }
}

impl IntoElement for SelectableLabel {
    type Element = Self;
    fn into_element(self) -> Self { self }
}

impl Element for SelectableLabel {
    type RequestLayoutState = TextSelectionHandle;
    type PrepaintState = Option<VisibleText>;
    fn id(&self) -> Option<ElementId> { Some(self.selection.id()) }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(&mut self, id: Option<&GlobalElementId>, inspector: Option<&InspectorElementId>,
        window: &mut Window, cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let (layout, ()) = self.styled.request_layout(id, inspector, window, cx);
        (layout, self.selection.layout(id, window, cx))
    }
    fn prepaint(&mut self, id: Option<&GlobalElementId>, inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>, handle: &mut Self::RequestLayoutState, window: &mut Window, cx: &mut App,
    ) -> Self::PrepaintState {
        self.styled.prepaint(id, inspector, bounds, &mut (), window, cx);
        Some(self.selection.prepaint(handle, self.styled.layout(), &self.text, self.text.len(), window, cx))
    }
    fn paint(&mut self, id: Option<&GlobalElementId>, inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>, handle: &mut Self::RequestLayoutState, visible: &mut Self::PrepaintState,
        window: &mut Window, cx: &mut App,
    ) {
        if let Some(visible) = visible.take() {
            self.selection.paint(handle, self.styled.layout(), &self.text, self.text.len(), visible, window, cx);
        }
        self.styled.paint(id, inspector, bounds, &mut (), &mut (), window, cx);
    }
}
