//! One snapped footprint for the foreground pixel and its finite light.
use gpui::{Bounds, Pixels, Point, Rgba, Window, fill, px, size};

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
