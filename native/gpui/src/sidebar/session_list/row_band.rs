use std::rc::Rc;

use gpui::{
    App, Bounds, Element, ElementId, Entity, GlobalElementId, InspectorElementId, LayoutId, Pixels,
    Style, Window, point, px, relative, size,
};
use pion_ui::sidebar::{SidebarMode, SidebarMotion};

use super::super::tree::DisplayRow;
use super::{
    Insets, SidebarView, face_height,
    measured_row::{PaintedRow, RowGlass, has_visible_area},
    occupied_heights, row_height,
};

/// Immutable preorder and prefix geometry for one display snapshot and DPI.
/// Each slot keeps its original ordinal, including across zero-height rows.
pub(in crate::sidebar) struct RowPlan {
    rows: Vec<DisplayRow>,
    slots: Vec<Slot>,
    height: f32,
}

struct Slot {
    title: super::title::TitleCache,
    index: usize,
    device_top: f32,
    device_bottom: f32,
    partial: bool,
}

impl RowPlan {
    pub(in crate::sidebar) fn new(rows: Vec<DisplayRow>, scale: f32) -> Self {
        let heights = occupied_heights(&rows);
        let mut slots = Vec::with_capacity(rows.len());
        let mut device_y = 0.;
        for (index, height) in heights.into_iter().enumerate() {
            // Match GPUI's pre-layout snapping of each absolute slot height,
            // including ties toward zero. Snap before summing, not after.
            let device_height = (height * scale - 0.5).ceil();
            if device_height <= 0. {
                continue;
            }
            let device_top = device_y;
            device_y += device_height;
            slots.push(Slot {
                title: Default::default(),
                index,
                device_top,
                device_bottom: device_y,
                partial: height < row_height(&rows[index].row),
            });
        }
        Self {
            rows,
            slots,
            height: device_y / scale,
        }
    }

    pub(in crate::sidebar) fn rows(&self) -> &[DisplayRow] {
        &self.rows
    }
}

/// The native scroll region measures one full-height band. Prepaint uses the
/// current translated bounds and inherited clip, so clamping, resize and
/// scroll all take effect in the same frame without a stale viewport estimate.
pub(super) struct RowBand {
    pub plan: Rc<RowPlan>,
    pub owner: Entity<SidebarView>,
    pub motion: SidebarMotion,
    pub extent: [f32; 2],
    pub insets: Insets,
    pub width: f32,
    pub enabled: bool,
    pub searching: bool,
    pub glass: Option<RowGlass>,
}

impl Element for RowBand {
    type RequestLayoutState = LayoutId;
    type PrepaintState = Vec<PaintedRow>;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, LayoutId) {
        let style = Style {
            size: size(relative(1.).into(), px(self.plan.height).into()),
            flex_shrink: 0.,
            ..Style::default()
        };
        let layout = window.request_layout(style, [], cx);
        (layout, layout)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<PaintedRow> {
        let clip = window.content_mask().bounds;
        let scale = window.scale_factor();
        let offset_y = window.pixel_snap(window.element_offset().y);
        // Read the actual unscrolled layout. Undoing the offset in `bounds`
        // would already have lost precision on a long, scrolled catalog.
        let unscrolled = window.with_absolute_element_offset(point(px(0.), px(0.)), |window| {
            window.layout_bounds(*layout)
        });
        let projection = SlotProjection {
            device_origin: (unscrolled.top().as_f32() * scale).round(),
            offset_y,
            scale,
        };
        #[cfg(test)]
        super::tests::measure_slots(
            self.plan
                .slots
                .iter()
                .map(|slot| projection.bounds(slot, bounds)),
            clip,
            cx,
        );
        if clip.size.width <= px(0.) || clip.size.height <= px(0.) {
            return Vec::new();
        }
        // A flying face may enter from outside its original slot. Include its
        // largest possible Y travel and charge; the exact pose clips below.
        let travel = if self.motion.is_animating() {
            self.extent[1].clamp(1., 1_000_000.) + 8.
        } else {
            0.
        };
        let slots = &self.plan.slots;
        let candidates = projection.candidates(slots, clip, travel);
        #[cfg(test)]
        super::tests::record_candidates(candidates.len(), cx);
        let count = self.plan.rows.len() + 1;
        let mut children = Vec::new();
        let mut floating = None;
        let sorting = self.owner.read(cx).sorting.enabled;
        if sorting { self.owner.update(cx, |view, _| view.sorting.begin_frame()); }
        for slot in candidates {
            let row = &self.plan.rows[slot.index];
            let mut pose = self
                .motion
                .pose(SidebarMode::Sessions, slot.index + 1, count, self.extent);
            let mut dragged = false;
            if sorting {
                let (dy, source) = self.owner.update(cx, |view, _| view.sort_offset(&row.row, slot.device_top / scale));
                pose.offset[1] += dy;
                dragged = source;
            }
            let height = face_height(&row.row);
            let bounds = projection.bounds(slot, bounds);
            if pose.opacity <= 0.001
                || !has_visible_area(bounds, height, pose.offset, clip, slot.partial)
            {
                continue;
            }
            let child = self.owner.update(cx, |view, cx| view.render_measured_row(self, row, &slot.title, pose, height, window, cx));
            #[cfg(test)]
            super::tests::record_row(&row.row, cx);
            if dragged { floating = Some((child, bounds, slot.partial)); }
            else { children.push(child.prepaint(bounds, slot.partial, window, cx)); }
        }
        if let Some((child, bounds, partial)) = floating { children.push(child.prepaint(bounds, partial, window, cx)); }
        self.owner.read(cx).project.finish_tools();
        children
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut LayoutId,
        children: &mut Vec<PaintedRow>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let cover = self.owner.read(cx).shared.borrow().footer_cover;
        for child in children {
            if let Some(cover) = cover { child.behind_footer(cover); }
            child.paint(window, cx);
        }
    }
}

#[derive(Clone, Copy)]
struct SlotProjection {
    device_origin: f32,
    offset_y: Pixels,
    scale: f32,
}

impl SlotProjection {
    fn edge(&self, device_prefix: f32) -> Pixels {
        // Match layout_bounds: compose the absolute edge in device pixels,
        // convert to logical pixels, then add the snapped element offset.
        px((self.device_origin + device_prefix) / self.scale) + self.offset_y
    }

    fn candidates<'a>(&self, slots: &'a [Slot], clip: Bounds<Pixels>, travel: f32) -> &'a [Slot] {
        // A full group face can be fractionally taller than its snapped slot.
        let slack = 1. / self.scale;
        let first = slots
            .partition_point(|s| self.edge(s.device_bottom) + px(travel + slack) <= clip.top());
        let last = slots.partition_point(|s| self.edge(s.device_top) - px(travel) < clip.bottom());
        &slots[first..last]
    }

    fn bounds(&self, slot: &Slot, band: Bounds<Pixels>) -> Bounds<Pixels> {
        // GPUI converts the snapped device-space size separately; taking a
        // difference of translated logical edges loses aperture precision.
        Bounds {
            origin: point(band.left(), self.edge(slot.device_top)),
            size: size(
                band.size.width,
                px((slot.device_bottom - slot.device_top) / self.scale),
            ),
        }
    }
}

#[cfg(test)]
mod tests;

impl gpui::IntoElement for RowBand {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
