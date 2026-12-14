//! Carry a control's measured projection through GPUI's sorted Scene. Only
//! glyphs between its two paint barriers move, never text behind a popup.
use gpui::{Bounds, Pixels, ScaledPixels, Hsla, Quad, Window, TransformationMatrix, fill, px};
use std::borrow::Cow;

const OPEN: f32 = 0.458713;
pub(crate) const PANEL: f32 = 0.558713;
const CLOSE: f32 = 0.958713;
const TOOLTIP: f32 = 0.895132;

/// A popup already owns the replay slot. Its sharp labels must yield to
/// the tooltip, while all original ink remains available to optical replay.
pub fn paint_tooltip_cover(window: &mut Window, bounds: Bounds<Pixels>) {
    window.paint_quad(fill(bounds, Hsla::default())
        .border_color(Hsla { h: TOOLTIP, ..Default::default() })
        .corner_radii(bounds.size.width.max(bounds.size.height)));
}

/// Mark the control's foreground without changing layout, hit testing or
/// glyph rasterization. Like transcript markers, these are transparent quads.
/// Preserve fractional transforms in the two unused border colours rather
/// than deriving them from the pixel-snapped marker edges.
pub fn paint_projected_text(window: &mut Window, source: Bounds<Pixels>, target: Bounds<Pixels>,
    paint: impl FnOnce(&mut Window)) {
    paint_span(window, source, target, OPEN, paint);
}

/// A mounted panel moves its caret, selection, focus contours and colour
/// glyphs as well as ordinary label ink. Hit boxes stay in the original tree.
pub fn paint_projected_panel(window: &mut Window, source: Bounds<Pixels>, target: Bounds<Pixels>,
    paint: impl FnOnce(&mut Window)) {
    paint_span(window, source, target, PANEL, paint);
}

fn paint_span(window: &mut Window, source: Bounds<Pixels>, target: Bounds<Pixels>, kind: f32,
    paint: impl FnOnce(&mut Window)) {
    let [mut open, close] = markers(source, target, window.scale_factor());
    open.border_color.h = kind;
    window.paint_layer(open.bounds, |w| w.paint_quad(open));
    paint(window);
    window.paint_layer(close.bounds, |w| w.paint_quad(close));
}

pub(crate) fn markers(source: Bounds<Pixels>, target: Bounds<Pixels>, scale: f32) -> [gpui::PaintQuad; 2] {
    let sx = target.size.width / source.size.width;
    let sy = target.size.height / source.size.height;
    let tx = f32::from(target.origin.x - source.origin.x * sx) * scale;
    let ty = f32::from(target.origin.y - source.origin.y * sy) * scale;
    let bounds = source.dilate(px(1.) / scale);
    let marker = |h, s, l| fill(bounds, Hsla::default())
        .border_color(Hsla { h, s, l, a: 0. })
        .corner_radii(bounds.size.width.max(bounds.size.height));
    [marker(OPEN, sx, sy), marker(CLOSE, tx, ty)]
}

#[derive(Clone)]
struct Span {
    panel: bool,
    start: u32,
    end: u32,
    area: Bounds<ScaledPixels>,
    clip: Bounds<ScaledPixels>,
    matrix: TransformationMatrix,
}

pub(crate) struct Projections(Vec<Span>, Option<(u32, Rect)>);

impl Projections {
    pub(crate) fn read(quads: &[Quad]) -> Self {
        let mut spans = Vec::new();
        let mut cover = None;
        for (i, q) in quads.iter().enumerate() {
            if q.border_color.h == TOOLTIP && q.border_color.a == 0. {
                cover = Some((q.order, q.bounds.intersect(&q.content_mask.bounds)));
            }
            let a = q.border_color;
            if (a.h != OPEN && a.h != PANEL) || a.a != 0. { continue; }
            let Some(end) = quads[i+1..].iter().find(|e| e.border_color.h == CLOSE
                && e.border_color.a == 0. && e.bounds == q.bounds && e.content_mask == q.content_mask)
                else { continue; };
            let b = end.border_color;
            spans.push(Span {
                panel: a.h == PANEL,
                start: q.order, end: end.order, area: q.bounds, clip: q.content_mask.bounds,
                matrix: TransformationMatrix { rotation_scale: [[a.s, 0.], [0., a.l]], translation: [b.s, b.l] },
            });
        }
        Self(spans, cover)
    }

    pub(crate) fn panels(&self) -> Self {
        Self(self.0.iter().filter(|span| span.panel).cloned().collect(), None)
    }

    pub(crate) fn for_replay(mut self) -> Self {
        self.1 = None;
        self
    }

    fn owner(&self, order: u32, bounds: Bounds<ScaledPixels>) -> Option<&Span> {
        self.0.iter().rev().find(|s| s.start < order && order < s.end && s.area.intersects(&bounds))
    }

    pub(crate) fn geometry(&self, order: u32, bounds: Rect, mask: Rect) -> (Rect, Rect) {
        match self.owner(order, bounds) {
            Some(span) => (span.map(bounds), span.mask(mask)),
            None => (bounds, mask),
        }
    }

    pub(crate) fn apply<'a, T: Copy>(&self, items: &'a [T],
        fields: impl Fn(&mut T) -> (u32, &mut Rect, &mut Rect, Option<&mut TransformationMatrix>),
    ) -> Cow<'a, [T]> {
        let mut result = Cow::Borrowed(items);
        if self.0.is_empty() && self.1.is_none() { return result; }
        for (i, mut item) in items.iter().copied().enumerate() {
            let (order, bounds, mask, transform) = fields(&mut item);
            let span = self.owner(order, *bounds);
            let area = span.map_or(*bounds, |s| s.map(*bounds));
            if let Some(span) = span {
                if let Some(matrix) = transform {
                    *matrix = span.matrix.compose(*matrix);
                } else {
                    *bounds = area;
                }
                *mask = span.mask(*mask);
            }
            if let Some((_, cover)) = self.1.filter(|(end, _)| order < *end)
                && area.intersects(&cover) {
                // Retain the exposed portion at the nearest tooltip edge.
                let mut clip = *mask;
                let edges = [cover.left() - area.left(), area.right() - cover.right(),
                    cover.top() - area.top(), area.bottom() - cover.bottom()];
                let side = (0..4).max_by(|&i, &j| edges[i].0.total_cmp(&edges[j].0)).unwrap();
                match side {
                    0 => clip.size.width = (cover.left() - clip.left()).max(ScaledPixels(0.)),
                    1 => { clip.size.width = (clip.right() - cover.right()).max(ScaledPixels(0.)); clip.origin.x = cover.right(); }
                    2 => clip.size.height = (cover.top() - clip.top()).max(ScaledPixels(0.)),
                    _ => { clip.size.height = (clip.bottom() - cover.bottom()).max(ScaledPixels(0.)); clip.origin.y = cover.bottom(); }
                }
                *mask = mask.intersect(&clip);
            } else if span.is_none() { continue; }
            result.to_mut()[i] = item;
        }
        result
    }
}

type Rect = Bounds<ScaledPixels>;

impl Span {
    fn map(&self, mut rect: Rect) -> Rect {
        let m = self.matrix;
        let (sx, sy) = (m.rotation_scale[0][0], m.rotation_scale[1][1]);
        rect.origin.x = ScaledPixels(rect.origin.x.0 * sx + m.translation[0]);
        rect.origin.y = ScaledPixels(rect.origin.y.0 * sy + m.translation[1]);
        rect.size.width = rect.size.width * sx;
        rect.size.height = rect.size.height * sy;
        rect
    }

    // Move local ellipsis masks with the label. The inherited scrollport
    // stays fixed even when only part of the original row was visible.
    fn mask(&self, mask: Rect) -> Rect {
        let moved = self.map(mask);
        let c = self.clip;
        let left = if mask.left() <= c.left() { c.left() } else { moved.left().max(c.left()) };
        let top = if mask.top() <= c.top() { c.top() } else { moved.top().max(c.top()) };
        let right = if mask.right() >= c.right() { c.right() } else { moved.right().min(c.right()) };
        let bottom = if mask.bottom() >= c.bottom() { c.bottom() } else { moved.bottom().min(c.bottom()) };
        Bounds::from_corners(gpui::point(left, top), gpui::point(right.max(left), bottom.max(top)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size, bounds};

    #[test]
    fn stacked_tooltip_clips_only_earlier_sharp_labels_and_keeps_replay_ink() {
        let rect = |x, y, width, height| bounds(point(px(x), px(y)), size(px(width), px(height))).scale(1.);
        let mask = rect(0., 0., 200., 100.);
        let cover = rect(40., 25., 100., 40.);
        let clip = Projections(Vec::new(), Some((5, cover)));
        let items = [(3, rect(60., 32., 10., 14.), mask), (3, rect(35., 32., 10., 14.), mask),
            (6, rect(60., 32., 10., 14.), mask), (3, rect(30., 70., 12., 10.), mask)];
        let apply = |p: &Projections| p.apply(&items, |v| (v.0, &mut v.1, &mut v.2, None)).into_owned();
        let visible = apply(&clip);
        assert!(visible[0].1.intersect(&visible[0].2).is_empty());
        assert_eq!(visible[1].2.right(), cover.left());
        assert_eq!(visible[2..], items[2..]);
        assert_eq!(apply(&clip.for_replay()), items);
    }

    #[test]
    fn narrow_control_keeps_scroll_edges_and_moves_local_truncation_at_fractional_dpi() {
        let rect = |x, y, width, height| bounds(point(px(x), px(y)), size(px(width), px(height)));
        let scale = 1.5;
        let from = rect(20., 10., 120., 38.);
        let to = rect(17., 5., 119., 38.25);
        let clip = rect(0., 18., 240., 84.).scale(scale);
        let [mut a, b] = markers(from, to, scale);
        let marker = |p: gpui::PaintQuad, order| Quad {
            order, border_style: p.border_style, bounds: p.bounds.scale(scale),
            background: p.background, content_mask: gpui::ContentMask { bounds: clip },
            border_color: p.border_color, corner_radii: p.corner_radii.scale(scale),
            border_widths: Default::default(),
        };
        let projections = Projections::read(&[marker(a.clone(), 1), marker(b.clone(), 3)]);
        let label = rect(32., 18., 95., 22.).scale(scale);
        let (face, masked) = projections.geometry(2, from.scale(scale), label);
        for (a, b) in [(face.left(), to.scale(scale).left()), (face.right(), to.scale(scale).right()),
            (masked.left(), ScaledPixels((17. + 11.9) * scale)), (masked.top(), clip.top())] {
            assert!((a.0 - b.0).abs() < 0.001);
        }
        assert_eq!(projections.geometry(2, label, clip).1, clip);
        assert_eq!(projections.geometry(4, label, clip), (label, clip));
        assert_eq!(projections.panels().geometry(2, label, clip), (label, clip));
        a.border_color.h = PANEL;
        let panels = Projections::read(&[marker(a, 1), marker(b, 3)]).panels();
        assert_eq!(panels.geometry(2, label, clip), projections.geometry(2, label, clip));
        assert_eq!(panels.geometry(4, label, clip), (label, clip));
        assert_eq!(Projections::read(&[]).geometry(2, label, clip), (label, clip));
    }
}
