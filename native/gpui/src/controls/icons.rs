use gpui::{Bounds, IntoElement, PathBuilder, Pixels, Rgba, Styled, Window, canvas, point, px};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlIcon {
    Plus,
    ArrowUp,
    ChevronDown,
}

const WHITE: Rgba = Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };

/// Paint a geometric icon around the actual center of its unscaled bounds.
/// Rotation precedes world-axis scaling, with both transforms sharing that center.
pub fn paint_icon(kind: ControlIcon, bounds: Bounds<Pixels>, rotation: f32, scale: [f32; 2], window: &mut Window) {
    let bounds = crate::p4_models::panel_style::projected_icon(bounds);
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    let extent = width.min(height).max(0.0);
    if extent <= 0.0 || !extent.is_finite() || !scale.iter().all(|v| v.is_finite()) {
        return;
    }
    let center = [
        f32::from(bounds.origin.x) + width * 0.5,
        f32::from(bounds.origin.y) + height * 0.5,
    ];
    let points = icon_points(kind, extent);
    let points = transform_points(&points, center, rotation, scale);
    let mut path = PathBuilder::fill();
    path.move_to(point(px(points[0][0]), px(points[0][1])));
    for [x, y] in points.into_iter().skip(1) {
        path.line_to(point(px(x), px(y)));
    }
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, WHITE);
    }
}

/// Static icon occupying a square layout box.
pub fn control_icon(size: Pixels, kind: ControlIcon) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| paint_icon(kind, bounds, 0.0, [1.0, 1.0], window),
    )
    .w(size)
    .h(size)
}

fn icon_points(kind: ControlIcon, extent: f32) -> Vec<[f32; 2]> {
    let length = extent * 0.60;
    let half = length * 0.5;
    match kind {
        ControlIcon::Plus => {
            let arm = (extent * 0.06).max(1.0).min(length) * 0.5;
            vec![
                [-arm, -half], [arm, -half], [arm, -arm], [half, -arm],
                [half, arm], [arm, arm], [arm, half], [-arm, half],
                [-arm, arm], [-half, arm], [-half, -arm], [-arm, -arm],
            ]
        }
        ControlIcon::ChevronDown => {
            let rise = half * 0.60;
            let edge = (extent * 0.11).clamp(0.0, rise);
            vec![[-half, -rise + edge], [-half + edge, -rise], [0.0, rise - 1.6 * edge],
                [half - edge, -rise], [half, -rise + edge], [0.0, rise]]
        }
        ControlIcon::ArrowUp => {
            let stroke = (extent * 0.06).max(2.0).min(half);
            let arm = stroke * 0.5;
            let diagonal = stroke * std::f32::consts::FRAC_1_SQRT_2;
            let join = -half + arm + diagonal;
            vec![
                [0.0, -half], [half, 0.0], [half - diagonal, diagonal],
                [arm, join], [arm, half], [-arm, half], [-arm, join],
                [-half + diagonal, diagonal], [-half, 0.0],
            ]
        }
    }
}

fn transform_points(points: &[[f32; 2]], center: [f32; 2], rotation: f32, scale: [f32; 2]) -> Vec<[f32; 2]> {
    let (sin, cos) = if rotation.is_finite() { rotation.sin_cos() } else { (0.0, 1.0) };
    points.iter().map(|[x, y]| [
        center[0] + (x * cos - y * sin) * scale[0],
        center[1] + (x * sin + y * cos) * scale[1],
    ]).collect()
}

#[cfg(test)]
mod tests {
    use super::{ControlIcon, WHITE, icon_points, transform_points};

    #[test]
    fn icons_share_white_and_transform_about_the_unscaled_box_center() {
        assert_eq!([WHITE.r, WHITE.g, WHITE.b, WHITE.a], [1.0; 4]);
        let center = [31.25, 47.75];
        let angle: f32 = 0.73;
        let scale = [1.14, 0.83];
        let (sin, cos) = angle.sin_cos();
        for kind in [ControlIcon::Plus, ControlIcon::ArrowUp, ControlIcon::ChevronDown] {
            let points = icon_points(kind, 24.0);
            let min_x = points.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
            let max_x = points.iter().map(|p| p[0]).fold(f32::NEG_INFINITY, f32::max);
            let min_y = points.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
            let max_y = points.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max);
            assert!((min_x + max_x).abs() < 1e-5);
            assert!((min_y + max_y).abs() < 1e-5);
            let transformed = transform_points(&points, center, angle, scale);
            for (p, result) in points.iter().zip(&transformed) {
                let x = (result[0] - center[0]) / scale[0];
                let y = (result[1] - center[1]) / scale[1];
                assert!((x * cos + y * sin - p[0]).abs() < 1e-5);
                assert!((-x * sin + y * cos - p[1]).abs() < 1e-5);
            }
            assert_eq!(transform_points(&[[0.0, 0.0]], center, angle, scale)[0], center);
        }
    }
}
