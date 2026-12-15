//! Shared foreground glow and measured finite lights.
use gpui::{Bounds, BoxShadow, Pixels, Point, Rgba, Window, fill, point, px, rgb, size};
use pion_ui::effects::motion::{Cycle, Pulse};

pub(crate) const RUNNING_INK: u32 = 0xff8725;
pub(crate) const RUNNING_LIGHT: [f32; 3] = [1., 0.23, 0.025];
pub(crate) const RUNNING_PULSE: Pulse = Pulse {
    cycle: Cycle { period: 1.8, phase: std::f32::consts::FRAC_PI_2 }, floor: 0., power: 1,
};

pub(crate) fn glow(window: &mut Window, bounds: Bounds<Pixels>, diameter: f32, strength: f32) {
    window.paint_drop_shadows(bounds, (bounds.size.height * 0.5).into(), &[BoxShadow {
        color: rgb(crate::theme::SIGNAL_ORANGE).opacity(strength).into(),
        offset: Default::default(), blur_radius: px(diameter * 0.5), spread_radius: px(0.), inset: false,
    }]);
}

/// Inset the rounded caps so the light ends at the measured fill, even for a single dot.
pub(crate) fn rail_light(window: &Window, left: Point<Pixels>, right: Pixels, stroke: f32, power: f32, color: [f32; 3]) {
    let stroke = stroke.min((right - left.x).as_f32());
    let inset = px(stroke * 0.5);
    let start = point(left.x + inset, left.y);
    let end = point(right - inset, left.y);
    super::content_glass::light(window, start, (end.x > start.x).then_some(end), stroke, power, color);
}

pub(crate) struct Pixel(Bounds<Pixels>, Rgba);

impl Pixel {
    pub(crate) fn measure(window: &Window, center: Point<Pixels>, width: f32, ink: Rgba, power: f32) -> Self {
        let side = window.pixel_snap(px(width));
        let mut square = Bounds::centered_at(center, size(side, side));
        square.origin = window.pixel_snap_point(square.origin);
        if power > 0. {
            super::content_glass::light(window, square.center(), None, side.as_f32(), power, [1., 0.19, 0.018]);
        }
        Self(square, ink)
    }

    pub(crate) fn paint(self, window: &mut Window) {
        window.paint_quad(fill(self.0, self.1));
    }
}
