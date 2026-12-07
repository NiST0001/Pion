//! Oneiron sender glyph glow and icon lamps, driven by the existing Button hover.

use gpui::{App, Bounds, Div, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId,
    PathBuilder, Pixels, Point, Rgba, Window, canvas, div, point, prelude::*, px};
use gpui_wgpu::SenderGlow;
use pion_raytrace_lab::ui_material::{UiLight, UiLightShape};
use pion_ui::animation::ScalarTransition;

use super::ChatFrameState;

const LIGHT_ID: u64 = 12_660;
const LIGHT_COUNT: u64 = 5;

#[derive(Default)]
pub(super) struct Hover {
    curve: ScalarTransition,
    hovered: bool,
    displayed: f32,
}

impl Hover {
    pub(super) fn set(&mut self, hovered: bool, now: f64) -> bool {
        if self.hovered == hovered { return false; }
        self.hovered = hovered;
        self.curve = ScalarTransition::new(self.displayed);
        self.curve.retarget(now, if hovered { 1. } else { 0. }, if hovered { 0.160 } else { 0.220 });
        true
    }

    pub(super) fn sample(&mut self, now: f64, reduced: bool) -> (f32, bool) {
        if reduced {
            self.curve = ScalarTransition::new(if self.hovered { 1. } else { 0. });
        }
        self.displayed = self.curve.sample(now);
        (self.displayed, self.curve.active(now))
    }
}

// The existing sender retirement hook clears both kinds of feedback.
pub(super) fn retire_lights(frame: &ChatFrameState) {
    let mut frame = frame.borrow_mut();
    frame.status_lights.retain(|light| !(LIGHT_ID..LIGHT_ID + LIGHT_COUNT).contains(&light.id));
    frame.sender_glow = None;
}

fn measure_glyph_glow(text: Bounds<Pixels>, clip: Bounds<Pixels>, scale: f32, strength: f32) -> Option<SenderGlow> {
    let edges = |b: Bounds<Pixels>| [b.left(), b.top(), b.right(), b.bottom()].map(f32::from);
    let clip_edges = edges(clip);
    if !scale.is_finite() || scale <= 0. || !strength.is_finite() || strength <= 0.
        || !edges(text).into_iter().chain(clip_edges).all(f32::is_finite)
        || text.intersect(&clip).is_empty()
    { return None; }
    // Match GPUI's snapped glyph clip, in physical pixels. The original
    // `.truncate()` mask belongs to this label and excludes text behind it.
    let [l, t, r, b] = clip_edges.map(|v| v * scale);
    let bounds = [l.floor(), t.floor(), r.ceil(), b.ceil()];
    (bounds.into_iter().all(f32::is_finite) && bounds[0] < bounds[2] && bounds[1] < bounds[3])
        .then_some(SenderGlow { bounds, strength })
}

struct GlowLabel {
    label: &'static str,
    gain: f32,
    scratch: ChatFrameState,
}

impl IntoElement for GlowLabel {
    type Element = Self;
    fn into_element(self) -> Self { self }
}

// Proxy the original plain text element without adding a layout or paint node.
impl Element for GlowLabel {
    type RequestLayoutState = <&'static str as Element>::RequestLayoutState;
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }

    fn request_layout(&mut self, id: Option<&GlobalElementId>, inspector: Option<&InspectorElementId>,
        window: &mut Window, cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.label.request_layout(id, inspector, window, cx)
    }

    fn prepaint(&mut self, id: Option<&GlobalElementId>, inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>, layout: &mut Self::RequestLayoutState, window: &mut Window, cx: &mut App,
    ) {
        self.label.prepaint(id, inspector, bounds, layout, window, cx);
        self.scratch.borrow_mut().sender_glow = (window.is_visible() && window.is_window_active() && layout.len() > 0)
            .then(|| measure_glyph_glow(layout.bounds(), window.content_mask().bounds, window.scale_factor(), self.gain))
            .flatten();
    }

    fn paint(&mut self, id: Option<&GlobalElementId>, inspector: Option<&InspectorElementId>, bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState, prepaint: &mut (), window: &mut Window, cx: &mut App,
    ) {
        self.label.paint(id, inspector, bounds, layout, prepaint, window, cx);
    }
}

#[derive(Clone, Copy)]
enum Mark { Triangle, Chevron }

impl Mark {
    fn points(self, center: Point<Pixels>) -> [Point<Pixels>; 3] {
        let (back, tip, half_h) = match self {
            Self::Triangle => (-3.6, 3.8, 4.6),
            Self::Chevron => (-2.3, 2.1, 3.6),
        };
        [(back, -half_h), (tip, 0.), (back, half_h)].map(|(x, y)| center + point(px(x), px(y)))
    }

    fn lights(self, [top, tip, bottom]: [Point<Pixels>; 3], viewport: [f32; 2], clip: [f32; 4], gain: f32)
        -> impl Iterator<Item = UiLight> {
        let (index, back) = match self { Self::Triangle => (0, Some((bottom, top))), Self::Chevron => (3, None) };
        let xy = |p: Point<Pixels>| [p.x.as_f32(), p.y.as_f32()];
        [Some((top, tip)), Some((tip, bottom)), back].into_iter().enumerate().filter_map(move |(i, arm)| {
            let (a, b) = arm?;
            if gain <= 0. { return None; }
            UiLight {
                id: LIGHT_ID + index + i as u64,
                center: xy(a), viewport, color: [1., 0.23, 0.035], power: 0.95 * gain,
                // Wider than the crisp foreground stroke so the emitter stays visible around it.
                shape: UiLightShape::Segment { end: xy(b), stroke: 2.8 },
            }.clipped_to(clip)
        })
    }

    fn face(self, ink: Rgba, gain: f32, scratch: Option<ChatFrameState>) -> Div {
        let width = match self { Self::Triangle => 12., Self::Chevron => 8. };
        div().w(px(width)).h(px(14.)).flex_none().relative().child(canvas(
            move |bounds: Bounds<Pixels>, window, _| {
                let points = self.points(bounds.center());
                if let Some(scratch) = &scratch
                    && gain > 0. && window.is_visible() && window.is_window_active()
                {
                    let viewport = window.viewport_size();
                    let clip = window.content_mask().bounds.intersect(&Bounds::new(point(px(0.), px(0.)), viewport));
                    let clip = [clip.left(), clip.top(), clip.right(), clip.bottom()].map(f32::from);
                    scratch.borrow_mut().status_lights.extend(self.lights(points,
                        [viewport.width.into(), viewport.height.into()], clip, gain));
                }
                points
            },
            move |_, [top, tip, bottom], window, _| {
                let mut path = PathBuilder::stroke(px(1.2));
                path.move_to(top);
                path.line_to(tip);
                path.line_to(bottom);
                if matches!(self, Self::Triangle) { path.close(); }
                if let Ok(path) = path.build() { window.paint_path(path, ink); }
            },
        ).absolute().inset_0().size_full())
    }
}

pub(super) fn content(label: &'static str, narrow: bool, ink: Rgba, gain: f32, scratch: Option<ChatFrameState>) -> Div {
    let text_size = if narrow { if label == "开始对话" { 15. } else { 16. } } else { 19. };
    let text = div().min_w_0().truncate().text_size(px(text_size));
    let text = if let Some(frame) = scratch.clone().filter(|_| gain > 0.) {
        text.child(GlowLabel { label, gain, scratch: frame })
    } else {
        text.child(label)
    };
    div().max_w(gpui::relative(1.)).min_w_0().overflow_hidden().flex().items_center().gap(px(if narrow { 3. } else { 7. }))
        .child(Mark::Triangle.face(ink, gain, scratch.clone()))
        .child(text)
        .child(Mark::Chevron.face(ink, gain, scratch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_reverses_from_presented_gain_and_reduced_snaps() {
        let mut hover = Hover::default();
        assert!(hover.set(true, 0.));
        assert_eq!(hover.sample(0.08, false), (0.5, true));
        assert!(hover.set(false, 0.09));
        assert_eq!(hover.sample(0.09, false), (0.5, true));
        let (dimmed, moving) = hover.sample(0.20, false);
        assert!(moving && (dimmed - 0.25).abs() < 1e-6);
        assert!(hover.set(true, 0.21));
        assert_eq!(hover.sample(0.21, false), (dimmed, true));
        assert_eq!(hover.sample(0.371, false), (1., false));
        assert!(hover.set(false, 0.40));
        assert_eq!(hover.sample(0.621, false), (0., false));
        assert!(hover.set(true, 1.));
        assert_eq!(hover.sample(1., true), (1., false));
    }

    #[test]
    fn sender_scope_tracks_snapped_text_clip_and_resets() {
        let rect = |l, t, r, b| Bounds::from_corners(point(px(l), px(t)), point(px(r), px(b)));
        let text = rect(7.25, 5.5, 39.75, 19.75);
        let clip = rect(8.25, 5.5, 39.75, 17.75);
        let scope = measure_glyph_glow(text, clip, 1.5, 0.5);
        assert_eq!(scope, Some(SenderGlow { bounds: [12., 8., 60., 27.], strength: 0.5 }));
        assert!(measure_glyph_glow(rect(1., 2., 3., 4.), clip, 1.5, 1.).is_none());
        assert!(measure_glyph_glow(text, clip, 1.5, 0.).is_none());
        assert!(measure_glyph_glow(text, clip, f32::NAN, 1.).is_none());
        let frame = ChatFrameState::default();
        frame.borrow_mut().sender_glow = scope;
        frame.borrow_mut().clear();
        assert!(frame.borrow().sender_glow.is_none());
    }

    #[test]
    fn sender_lamps_follow_measured_ink_clip_and_retire_independently() {
        let frame = ChatFrameState::default();
        let viewport = [100., 60.];
        let bounds = [0., 0., 100., 60.];
        let triangle = Mark::Triangle.points(point(px(15.), px(30.)));
        let chevron = Mark::Chevron.points(point(px(80.), px(30.)));
        let mut lights: Vec<_> = Mark::Triangle.lights(triangle, viewport, bounds, 0.5)
            .chain(Mark::Chevron.lights(chevron, viewport, bounds, 0.5)).collect();
        assert_eq!(lights.len(), LIGHT_COUNT as usize);
        assert!(lights.iter().all(|light| light.power == 0.95 * 0.5));
        assert_eq!(Mark::Chevron.lights(chevron, viewport, bounds, 0.).count(), 0);
        assert_eq!(Mark::Triangle.lights(triangle, viewport, [25., 0., 100., 60.], 1.).count(), 0);
        let clipped: Vec<_> = Mark::Triangle.lights(triangle, viewport, [15., 0., 100., 60.], 1.).collect();
        assert_eq!(clipped.len(), 2); // The back edge is entirely outside the clip.
        assert!(clipped.iter().all(|light| matches!(light.shape, UiLightShape::ClippedSegment { .. })));
        lights.push(UiLight { id: 9_100, ..lights[0] });
        frame.borrow_mut().status_lights = lights;
        frame.borrow_mut().sender_glow = Some(SenderGlow { bounds, strength: 0.5 });
        retire_lights(&frame);
        assert!(frame.borrow().sender_glow.is_none());
        assert_eq!(frame.borrow().status_lights.iter().map(|light| light.id).collect::<Vec<_>>(), [9_100]);
    }
}
