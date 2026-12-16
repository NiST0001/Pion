//! A full-height, fixed-pitch slot inside an existing scroll viewport.
//! Materialize only rows inside the current, already translated aperture.
use gpui::{AnyElement, App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, Style, Window, point, px, relative, size};
use std::ops::Range;

#[derive(Clone, Copy)]
pub struct RowGrid {
    pub columns: usize,
    left: Pixels,
    width: Pixels,
    device_top: f32,
    scale: f32,
    offset: Pixels,
    pitch: f32,
    cell: gpui::Size<Pixels>,
}

impl RowGrid {
    pub fn bounds(&self, index: usize) -> Bounds<Pixels> {
        let x = self.left + px((index % self.columns) as f32 * self.pitch / self.scale);
        let y = self.row_top(index / self.columns);
        Bounds::new(point(x, y), self.cell)
    }

    /// Predict the next layout in the current scroll space, including device-pixel rounding.
    pub fn resized_squares(&self, side: f32, gap: f32) -> Self {
        let (side, gap) = row_metrics(side, gap, self.scale);
        let (columns, card) = grid(self.width, side, gap, self.scale);
        let edge = px(card / self.scale);
        Self { columns, pitch: card + gap, cell: size(edge, edge), ..*self }
    }

    /// The nearest occupied slot, including gaps and the incomplete last row.
    pub fn nearest(&self, at: gpui::Point<Pixels>, count: usize) -> Option<usize> {
        let last = count.checked_sub(1)?;
        let first = self.bounds(0).center();
        let step = |delta: Pixels| (delta.as_f32() * self.scale / self.pitch).round().max(0.) as usize;
        let row = step(at.y - first.y).min(last / self.columns);
        let col = step(at.x - first.x).min(self.columns - 1);
        Some((row * self.columns + col).min(last))
    }

    fn row_top(&self, row: usize) -> Pixels {
        px((self.device_top + row as f32 * self.pitch) / self.scale) + self.offset
    }
}

#[derive(Clone, Copy)]
enum Shape { Rows, Squares, Aspect(f32) }

pub struct RowBand<F> {
    count: usize,
    height: f32,
    gap: f32,
    shape: Shape,
    build: F,
}

impl<F> RowBand<F>
where F: FnMut(Range<usize>, RowGrid, &mut Window, &mut App) -> Vec<AnyElement> + 'static,
{
    pub fn new(count: usize, height: f32, gap: f32, build: F) -> Self {
        Self { count, height, gap, build, shape: Shape::Rows }
    }

    pub fn squares(count: usize, side: f32, gap: f32, build: F) -> Self {
        Self { shape: Shape::Squares, ..Self::new(count, side, gap, build) }
    }

    /// A single card whose final height follows its measured column width.
    pub fn aspect(ratio: f32, build: F) -> Self {
        Self { shape: Shape::Aspect(ratio), ..Self::new(1, 0., 0., build) }
    }
}

fn row_metrics(height: f32, gap: f32, scale: f32) -> (f32, f32) {
    // GPUI snaps the explicit height and the flex gap independently.
    let snap = |logical: f32| (logical * scale - 0.5_f32).ceil();
    (snap(height), snap(gap))
}

// Use device pixels for both the height calculation and per-card placement.
fn grid(width: Pixels, side: f32, gap: f32, scale: f32) -> (usize, f32) {
    let width = (width.as_f32() * scale).round();
    let columns = ((width + gap) / (side + gap)).floor().max(1.) as usize;
    let cell = ((width + gap) / columns as f32).floor() - gap;
    (columns, cell.min((side * 1.25).floor()))
}

fn visible_rows(count: usize, top: impl Fn(usize) -> Pixels, height: Pixels, clip: Bounds<Pixels>) -> Range<usize> {
    // Binary partition of the implicit slots; there is no per-row layout
    // placeholder and a clip covering only the gap admits no row.
    let partition = |before: &dyn Fn(usize) -> bool| {
        let (mut lo, mut hi) = (0, count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if before(mid) { lo = mid + 1; } else { hi = mid; }
        }
        lo
    };
    partition(&|i| top(i) + height <= clip.top())..partition(&|i| top(i) < clip.bottom())
}

impl<F> IntoElement for RowBand<F>
where F: FnMut(Range<usize>, RowGrid, &mut Window, &mut App) -> Vec<AnyElement> + 'static,
{
    type Element = Self;
    fn into_element(self) -> Self { self }
}

impl<F> Element for RowBand<F>
where F: FnMut(Range<usize>, RowGrid, &mut Window, &mut App) -> Vec<AnyElement> + 'static,
{
    type RequestLayoutState = LayoutId;
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, LayoutId) {
        let scale = window.scale_factor();
        let (card, gap) = row_metrics(self.height, self.gap, scale);
        let count = self.count;
        let height = move |columns: usize, side: f32| {
            let rows = count.div_ceil(columns);
            px((side * rows as f32 + gap * rows.saturating_sub(1) as f32) / scale)
        };
        let mut style = Style { flex_shrink: 0., ..Style::default() };
        style.size.width = relative(1.).into();
        let layout = if let Shape::Aspect(ratio) = self.shape {
            style.aspect_ratio = Some(ratio);
            window.request_layout(style, [], cx)
        } else if matches!(self.shape, Shape::Squares) {
            window.request_measured_layout(style, move |known, available, _, _| {
                let width = known.width.unwrap_or_else(|| match available.width {
                    AvailableSpace::Definite(width) => width,
                    _ => px(card / scale),
                });
                let (columns, side) = grid(width, card, gap, scale);
                size(width, height(columns, side))
            })
        } else {
            style.size.height = height(1, card).into();
            window.request_layout(style, [], cx)
        };
        (layout, layout)
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, layout: &mut LayoutId, window: &mut Window, cx: &mut App) -> Self::PrepaintState {
        let scale = window.scale_factor();
        let (card, gap) = row_metrics(self.height, self.gap, scale);
        let (columns, card) = match self.shape {
            Shape::Rows => (1, card),
            Shape::Squares => grid(bounds.size.width, card, gap, scale),
            Shape::Aspect(_) => (1, bounds.size.height.as_f32() * scale),
        };
        let offset = window.pixel_snap(window.element_offset().y);
        // Start from the unscrolled device origin to avoid losing precision
        // from subtracting a large translated scroll coordinate.
        let origin = window.with_absolute_element_offset(point(px(0.), px(0.)), |window| window.layout_bounds(*layout));
        let device_top = (origin.top().as_f32() * scale).round();
        let clip = window.content_mask().bounds;
        let height = px(card / scale);
        let grid = RowGrid { columns, left: bounds.left(), width: bounds.size.width, device_top, scale, offset, pitch: card + gap,
            cell: size(if matches!(self.shape, Shape::Squares) { height } else { bounds.size.width }, height) };
        let visible = if height > px(0.) && clip.size.height.as_f32().is_finite()
            && clip.size.width.as_f32().is_finite() && !bounds.intersect(&clip).is_empty() {
            let rows = visible_rows(self.count.div_ceil(columns), |row| grid.row_top(row), height, clip);
            rows.start * columns..(rows.end * columns).min(self.count)
        } else { 0..0 };
        let mut children = (self.build)(visible.clone(), grid, window, cx);
        for (i, child) in visible.zip(&mut children) {
            let rect = grid.bounds(i);
            child.prepaint_as_root(rect.origin, rect.size.map(AvailableSpace::Definite), window, cx);
        }
        children
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut LayoutId, children: &mut Self::PrepaintState, window: &mut Window, cx: &mut App) {
        for child in children { child.paint(window, cx); }
    }
}
