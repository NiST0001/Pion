//! One canvas, batched background and artwork. No per-tile views or textures.
use super::{Frame, motion, random, smooth};
use gpui::{Bounds, BoxShadow, Edges, Pixels, Window, canvas, div, fill, point, prelude::*, px, rgb, rgba, size};

// Midtone of the procedural dawn sky's graphite field, in sRGB.
const DAWN_GRAPHITE: u32 = 0x0e0e0d;

fn square(x: f32, y: f32, w: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x - w / 2.), px(y - w / 2.)), size(px(w), px(w)))
}

fn ink(rgb: u32, alpha: f64) -> gpui::Rgba {
    rgba((rgb << 8) | (alpha * 255.).round() as u32)
}

// Keep a stable, centred mosaic behind the much finer lily. The same tiles
// open at the same times when playback is paused, scrubbed or looped.
pub(super) fn veil_blocks(bounds: Bounds<Pixels>, veil: f64, mut draw: impl FnMut(Bounds<Pixels>, f64)) {
    if veil == 1. { return draw(bounds, 1.); }
    if veil == 0. { return; }

    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();
    let pitch = (w.min(h) / 14.).max(w.max(h) / 32.);
    let cols = (w / pitch).ceil() as i32;
    let rows = (h / pitch).ceil() as i32;
    let center = bounds.center();
    let radius = w.hypot(h) * 0.5;
    let mut scatter = random(619);
    for row in 0..rows {
        let y = (row as f32 + 0.5 - rows as f32 * 0.5) * pitch;
        for col in 0..cols {
            let x = (col as f32 + 0.5 - cols as f32 * 0.5) * pitch;
            let distance = f64::from(x.hypot(y) / radius);
            let start = 0.46 * distance + 0.34 * scatter();
            let alpha = smooth(start + 0.20, start, 1. - veil);
            if alpha > 0. {
                let tile = square(center.x.as_f32() + x, center.y.as_f32() + y, pitch);
                draw(tile.intersect(&bounds), alpha);
            }
        }
    }
}

fn paint(frame: Frame, preview: bool, bounds: Bounds<Pixels>, window: &mut Window) {
    window.paint_layer(bounds, |window| {
        veil_blocks(bounds, frame.veil(), |tile, alpha| window.paint_quad(fill(tile, ink(DAWN_GRAPHITE, alpha))));
    });
    let scale = window.scale_factor();
    let short = f32::from(bounds.size.width.min(bounds.size.height));
    let target = if preview { short } else { (short * 0.78).min(600.) };
    // Snap the *whole* grid once so the two halves meet at fractional desktop DPI.
    let units = short * scale / 120.;
    let cell = (target * scale / 120.).round().max(1.).min(units.floor().max(units.min(1.))) / scale;
    let centre = bounds.center();
    let cx = (f32::from(centre.x) * scale).round() / scale;
    let cy = (f32::from(centre.y) * scale).round() / scale;
    window.paint_layer(bounds, |window| {
        let half = [bounds.size.width, bounds.size.height].map(|s| f64::from(s.as_f32() * 0.5 / cell));
        motion::draw(frame, half, |dot| {
            let x = cx + dot.x as f32 * cell;
            let y = cy + dot.y as f32 * cell;
            if let Some((color, radius, power, shift)) = dot.glow {
                let r = radius as f32 * cell;
                let shift = shift as f32 * cell;
                let halo = BoxShadow::new(px(0.), px(0.), ink(color, power).into()).blur_radius(px(r * 0.19));
                window.paint_drop_shadows(square(x + shift, y + shift, r * 0.48), px(r * 0.24).into(), &[halo]);
            }
            // Fade subpixel grains instead of letting device snapping blink them on and off.
            let w = dot.width as f32 * cell;
            let alpha = dot.alpha * f64::from((w * scale).min(1.).powi(2));
            let mut quad = fill(square(x, y, w.max(1. / scale)), ink(dot.color, alpha));
            if dot.seam > 0. && w * scale >= 3. {
                let edge = px(1. / scale);
                quad = quad
                    .border_widths(Edges { bottom: edge, right: edge, ..Default::default() })
                    .border_color(ink(0x0f1424, dot.seam * 0.011 * f64::from((w * scale).min(12.))));
            }
            window.paint_quad(quad);
        });
    });
}

pub(crate) fn overlay(frame: Option<Frame>) -> impl IntoElement {
    div()
        .id("oneiron-opening")
        .absolute()
        .inset_0()
        .size_full()
        .overflow_hidden()
        .occlude()
        .when(frame.is_none(), |overlay| overlay.bg(rgb(DAWN_GRAPHITE)))
        .on_scroll(|_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .children(frame.map(|frame| artwork(frame, Surface::Opening)))
}

pub(super) enum Surface {
    Opening,
    Preview { animate: bool },
}

pub(super) fn artwork(frame: Frame, surface: Surface) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            if bounds.intersect(&window.content_mask().bounds).is_empty() {
                return;
            }
            paint(frame, matches!(surface, Surface::Preview { .. }), bounds, window);
            if let Surface::Preview { animate } = surface {
                let segment = (bounds.size.width - px(20.)) / 3.;
                for i in 0..3 {
                    let start = point(bounds.left() + px(8.) + (segment + px(2.)) * i as f32, bounds.bottom() - px(5.));
                    window.paint_quad(fill(Bounds::new(start, size(segment, px(2.))), rgb(0x36363b)));
                    if i == frame.stage as usize {
                        window.paint_quad(fill(
                            Bounds::new(start, size(segment * frame.progress as f32, px(2.))),
                            rgb(0xff7629),
                        ));
                    }
                }
                if animate {
                    window.request_animation_frame();
                }
            }
        },
    )
    .size_full()
}
