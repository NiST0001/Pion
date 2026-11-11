use gpui::{canvas, point, prelude::*, px, rgb, Hsla, IntoElement, PathBuilder};

use crate::theme::NativePalette;

/// Static, bounded native decoration; no images, timers or hit targets.
pub fn ambient(palette: NativePalette) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let width = f32::from(bounds.size.width);
            let height = f32::from(bounds.size.height);
            if width <= 0. || height <= 0. { return; }
            let p = |x: f32, y: f32| {
                point(bounds.origin.x + px(width * x), bounds.origin.y + px(height * y))
            };
            let c = palette.colors();
            for strand in 0..18 {
                let offset = strand as f32 * 0.009;
                let mut path = PathBuilder::stroke(px(if strand % 6 == 0 { 1.4 } else { 0.7 }));
                path.move_to(p(0.23, 0.80 + offset * 0.3));
                path.cubic_bezier_to(
                    p(0.86, 0.29 + offset),
                    p(0.97, 0.93 - offset),
                    p(0.25 + offset, 0.25),
                );
                path.cubic_bezier_to(
                    p(0.96, 0.07 + offset),
                    p(0.96, 0.31 + offset),
                    p(0.59, 0.10 + offset),
                );
                if let Ok(path) = path.build() {
                    let color = if strand % 6 == 0 { c.warm } else { c.accent };
                    window.paint_path(path, Hsla::from(rgb(color)).alpha(0.10));
                }
            }
        },
    ).absolute().inset_0()
}
