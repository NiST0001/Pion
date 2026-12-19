//! The image desk has one outer split and, with a gallery, one nested split.
use super::*;
use crate::{controls::slider::{SliderInput, capture_pointer}, dock_view, workspace_dock::{Axis, Divider, Edge, Rect}};
use gpui::{Bounds, CursorStyle, MouseButton, MouseDownEvent, Pixels, Point};
use Pane::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pane { Editor, Preview, Gallery }

#[derive(Clone, Copy, Debug, PartialEq)]
struct Layout {
    order: [Pane; 3],
    // Index of the first of the two adjacent panes sharing the inner cut.
    pair: usize,
    axes: [Axis; 2],
    shares: [f32; 2],
}

impl Layout {
    fn initial(stacked: bool) -> Self {
        Self { order: [Editor, Preview, Gallery], pair: 1,
            axes: [if stacked { Axis::Y } else { Axis::X }, Axis::Y],
            shares: [if stacked { 0.40 } else { 0.36 }, 0.68] }
    }

    // Hiding the gallery and relocating a pane both promote the surviving split.
    fn without(self, pane: Pane) -> ([Pane; 2], usize) {
        let [a, b, c] = self.order;
        let rest = if pane == a { [b, c] } else if pane == b { [a, c] } else { [a, b] };
        let solo = if self.pair == 0 { c } else { a };
        (rest, usize::from(pane == solo))
    }

    fn slots(self, axis: Axis, gallery: bool) -> usize {
        if gallery { 1 + self.axes.into_iter().filter(|&a| a == axis).count() }
        else { 1 + usize::from(self.axes[self.without(Gallery).1] == axis) }
    }

    fn height(self, gallery: bool) -> f32 {
        match self.slots(Axis::Y, gallery) { 1 => 412., 2 => 556., _ => 988. }
    }

    fn rearrange(mut self, source: Pane, target: Pane, edge: Edge, gallery: bool) -> Self {
        if edge == Edge::Center {
            for p in &mut self.order {
                if *p == source { *p = target; } else if *p == target { *p = source; }
            }
            return self;
        }
        let axis = if matches!(edge, Edge::Left | Edge::Right) { Axis::X } else { Axis::Y };
        let before = matches!(edge, Edge::Left | Edge::Top);
        if !gallery {
            let (panes, cut) = self.without(Gallery);
            if (panes[0] == source) != before { self = self.rearrange(source, target, Edge::Center, false); }
            if self.axes[cut] != axis { self.axes[cut] = axis; self.shares[cut] = 0.5; }
            return self;
        }
        let (rest, surviving) = self.without(source);
        let pair = usize::from(rest[1] == target);
        let [a, b] = if before { [source, target] } else { [target, source] };
        let order = if pair == 0 { [a, b, rest[1]] } else { [rest[0], a, b] };
        let axes = [self.axes[surviving], axis];
        if order == self.order && axes == self.axes && (pair == self.pair || axes[0] == axis) { return self; }
        // Parallel cuts start as equal thirds. Perpendicular cuts retain the
        // surviving divider and share only the destination's space.
        let outer = if axes[0] == axis { if pair == 0 { 2. / 3. } else { 1. / 3. } }
            else { self.shares[surviving] };
        Self { order, pair, axes, shares: [outer, 0.5] }
    }

    fn frame(self, gallery: bool, area: [f32; 2]) -> Frame {
        let mut frame = Frame::default();
        let mut split = |slot: Rect, index: usize, counts: [f32; 2]| {
            let axis = self.axes[index];
            let (span, min) = match axis {
                Axis::X => (area[0] * slot.w, MIN_WIDTH),
                Axis::Y => (area[1] * slot.h, 212.),
            };
            let limits = [min * counts[0] / span, 1. - min * counts[1] / span];
            let ratio = self.shares[index].max(limits[0]).min(limits[1]);
            let divider = Divider { path: index as u8, axis, rect: slot, ratio };
            frame.cuts[index] = Some(Cut { divider, span, limits });
            slot.split(axis, ratio)
        };
        if gallery {
            let mut counts = [1.; 2];
            if self.axes[0] == self.axes[1] { counts[self.pair] = 2.; }
            let outer = split(Rect::UNIT, 0, counts);
            let pair = split(outer[self.pair], 1, [1.; 2]);
            let slots = if self.pair == 0 { [pair[0], pair[1], outer[1]] } else { [outer[0], pair[0], pair[1]] };
            for (pane, rect) in self.order.into_iter().zip(slots) { frame.panes[pane as usize] = Some(rect); }
        } else {
            let (panes, index) = self.without(Gallery);
            for (pane, rect) in panes.into_iter().zip(split(Rect::UNIT, index, [1.; 2])) {
                frame.panes[pane as usize] = Some(rect);
            }
        }
        frame
    }
}

// Includes the reserved half strips on either edge of a middle pane.
const MIN_WIDTH: f32 = 328.;

#[derive(Default)]
struct Frame {
    panes: [Option<Rect>; 3],
    cuts: [Option<Cut>; 2],
}

#[derive(Clone, Copy)]
struct Cut { divider: Divider, span: f32, limits: [f32; 2] }

impl Cut {
    fn shifted(self, delta: f32) -> f32 {
        (self.divider.ratio + delta / self.span).max(self.limits[0]).min(self.limits[1])
    }
}

#[derive(Clone, Copy)]
enum Drag {
    Resize { cut: Cut, start: Pixels, old: f32 },
    Move { source: Pane, at: Point<Pixels> },
}

pub(in crate::creation) struct Desk {
    layouts: [Layout; 2],
    stacked: bool,
    gallery: bool,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<Drag>,
}

impl Default for Desk {
    fn default() -> Self {
        Self { layouts: [false, true].map(Layout::initial), stacked: false, gallery: false,
            bounds: Default::default(), drag: None }
    }
}

impl Desk {
    pub(in crate::creation) fn reset(&mut self) {
        self.drag = None;
        self.layouts = [false, true].map(Layout::initial);
    }

    pub(in crate::creation) fn cancel(&mut self) -> bool {
        let Some(drag) = self.drag.take() else { return false };
        if let Drag::Resize { cut, old, .. } = drag {
            self.layouts[self.stacked as usize].shares[cut.divider.path as usize] = old;
        }
        true
    }

    // Use the same inset rectangles for the hint and the final mouse-up, even
    // when the pointer crosses the entire target between two painted frames.
    fn target(&self, source: Pane, at: Point<Pixels>) -> Option<(Layout, Rect, Edge)> {
        let bounds = self.bounds.get();
        let area = [bounds.size.width.as_f32(), bounds.size.height.as_f32()];
        let local = at - bounds.origin;
        let (x, y) = (local.x / bounds.size.width, local.y / bounds.size.height);
        let layout = self.layouts[self.stacked as usize];
        let frame = layout.frame(self.gallery, area);
        for target in [Editor, Preview, Gallery] {
            let Some(slot) = frame.panes[target as usize] else { continue };
            let r = slot.inset_to_pane(area);
            if target == source || x < r.x || x >= r.x + r.w || y < r.y || y >= r.y + r.h { continue; }
            let edge = Edge::at((x - r.x) / r.w, (y - r.y) / r.h);
            let next = layout.rearrange(source, target, edge, self.gallery);
            let columns = next.slots(Axis::X, self.gallery);
            if next == layout || columns > 1 && (self.stacked || area[0] < columns as f32 * MIN_WIDTH) { return None; }
            let size = [area[0], area[1].max(next.height(self.gallery))];
            let result = next.frame(self.gallery, size).panes[source as usize]?;
            return Some((next, result.inset_to_pane(size), edge));
        }
        None
    }

    fn input(&mut self, input: SliderInput, at: Point<Pixels>) -> bool {
        let Some(drag) = self.drag else { return false };
        if matches!(input, SliderInput::Cancel) { return self.cancel(); }
        let release = matches!(input, SliderInput::Release(_));
        match drag {
            Drag::Resize { cut, start, old } => {
                let pos = if cut.divider.axis == Axis::X { at.x } else { at.y };
                let share = if pos == start { old } else { cut.shifted((pos - start).as_f32()) };
                self.layouts[self.stacked as usize].shares[cut.divider.path as usize] = share;
            }
            Drag::Move { source, .. } if release => {
                if let Some((next, ..)) = self.target(source, at) { self.layouts[self.stacked as usize] = next; }
            }
            Drag::Move { source, .. } => self.drag = Some(Drag::Move { source, at }),
        }
        if release { self.drag = None; }
        true
    }
}

impl CreationPanel {
    pub(super) fn image_title(&self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let title = match pane { Editor => "图像创作", Preview => "画面预览", Gallery => "图片画廊" };
        let active = matches!(self.image_desk.drag, Some(Drag::Move { source, .. }) if source == pane);
        let key = ElementId::from(("image-title", pane as usize));
        let p = self.palette;
        let enabled = self.ready();
        let title_bar = div().id(key.clone()).flex_none().flex().items_center().gap_2().h(px(34.))
            .aria_label(title).when(enabled, |bar| bar.cursor(if active { CursorStyle::ClosedHand } else { CursorStyle::OpenHand })
                .tooltip(move |_, cx| cx.new(|_| StatusHint("拖到另一面板中心交换位置，拖到边缘分栏".into(),
                    p == NativePalette::Contrast)).into())
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    this.image_desk.drag = Some(Drag::Move { source: pane, at: e.position });
                    cx.stop_propagation();
                    cx.notify();
                })));
        let (bar, lift) = style::feedback(title_bar, key, self.wire.scope().epoch, enabled, p, window, cx);
        let ink = rgb(p.selection_ink()).opacity(lift);
        bar.child(div().text_size(type_px(18.)).text_color(rgb(p.colors().muted).blend(ink)).child("⠿"))
            .child(studio::heading(title).text_size(type_px(22.)).line_height(px(30.)).text_color(rgb(p.colors().text).blend(ink)))
    }

    fn image_divider(&self, cut: Cut, window: &mut Window, cx: &mut Context<Self>) -> Div {
        use studio::DividerInput::*;
        let d = cut.divider;
        let index = d.path as usize;
        let id = ElementId::from(("image-divider", index));
        let vertical = d.axis == Axis::X;
        let title = if vertical { "左右调整面板宽度" } else { "上下调整面板高度" };
        let bar = self.studio_divider(id.clone(), d.axis, title, move |this, input| {
            let desk = &mut this.image_desk;
            let layout = &mut desk.layouts[desk.stacked as usize];
            match input {
                Grab { double: true, .. } => desk.reset(),
                Grab { at, .. } => desk.drag = Some(Drag::Resize { cut, start: at, old: layout.shares[index] }),
                Step(delta) => layout.shares[index] = cut.shifted(delta),
            }
        }, window, cx);
        let p = self.palette;
        let (bar, lift) = style::feedback(bar, id, self.wire.scope().epoch, self.ready(), p, window, cx);
        let grip = div().rounded_full().bg(rgb(p.colors().muted).blend(rgb(p.selection_ink()).opacity(lift)))
            .map(|g| if vertical { g.w(px(3.)).h(px(36.)) } else { g.w(px(36.)).h(px(3.)) });
        dock_view::place(d.rect).child(dock_view::divider_strip(d).child(bar.flex().items_center().justify_center().child(grip)))
    }

    pub(super) fn image_panels(&mut self, editor: Div, stage: Div, gallery: Option<Div>,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let ready = self.ready();
        let desk = &mut self.image_desk;
        let measured = desk.bounds.clone();
        let size = measured.get().size;
        let width = if size.width > px(0.) { size.width.as_f32() } else { window.viewport_size().width.as_f32() - 36. };
        let full = gallery.is_some();
        let stacked = width < MIN_WIDTH * desk.layouts[0].slots(Axis::X, full).max(2) as f32;
        if !ready || desk.stacked != stacked || desk.gallery != full { desk.cancel(); }
        desk.stacked = stacked;
        desk.gallery = full;
        let layout = desk.layouts[stacked as usize];
        let height = layout.height(full);
        let area = [width, size.height.as_f32().max(height)];
        let frame = layout.frame(full, area);
        let owner = cx.weak_entity();
        let focus = window.use_keyed_state("image-desk-focus", cx, |_, cx| cx.focus_handle()).read(cx).clone();
        let mut surface = div().track_focus(&focus).relative().w_full().min_w_0()
            .h(px(height)).flex_grow(1.).flex_shrink_0()
            .child(gpui::canvas(move |bounds, window, _| {
                if measured.replace(bounds).size != bounds.size { window.request_animation_frame(); }
            }, move |_, _, window, _| {
                capture_pointer(window, move |input, position, cx| owner.update(cx, |this, cx| {
                    let changed = this.image_desk.input(input, position);
                    if changed { cx.notify(); }
                    changed
                }).unwrap_or(false));
            }).absolute().inset_0().size_full())
            .capture_any_mouse_down(cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                // A first drag needs Escape even when no control had focus. Keep an active editor focused.
                if event.button == MouseButton::Left && ready && !focus.contains_focused(window, cx) {
                    window.focus(&focus, cx);
                } else if event.button == MouseButton::Right && this.image_desk.cancel() {
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && this.image_desk.cancel() {
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        // Stable mount order keeps the editor, image cache and scroll views with their pane.
        for (slot, body) in frame.panes.into_iter().zip([Some(editor), Some(stage), gallery]) {
            if let (Some(rect), Some(body)) = (slot, body) {
                let [[l, r], [t, b]] = rect.seam_insets();
                surface = surface.child(dock_view::place(rect).child(body.absolute().w_auto()
                    .left(px(l)).right(px(r)).top(px(t)).bottom(px(b)).overflow_hidden()));
            }
        }
        for cut in frame.cuts.into_iter().flatten() {
            surface = surface.child(self.image_divider(cut, window, cx));
        }
        if let Some(Drag::Move { source, at }) = self.image_desk.drag
            && let Some((_, rect, edge)) = self.image_desk.target(source, at) {
            surface = surface.child(dock_view::preview(rect, edge, self.palette == NativePalette::Contrast));
        }
        surface
    }
}
