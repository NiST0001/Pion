//! Task marks share one stroke weight and the owning card's measured projection.
use crate::theme::{NativePalette, SIGNAL_ORANGE};
use gpui::{Div, ParentElement, PathBuilder, Styled, canvas, div, point, px, rgb};

pub(super) const SIZE: f32 = 26.;

pub(super) fn mark(state: &str, palette: NativePalette, size: f32) -> Div {
    let ink = match state {
        "in_progress" if palette != NativePalette::Contrast && !palette.is_light() => SIGNAL_ORANGE,
        "in_progress" => palette.selection_ink(),
        _ => palette.colors().muted,
    };
    let paths = strokes(state);
    let icon = canvas(|_, _, _| (), move |bounds, _, window, _| {
        let bounds = crate::p4_models::panel_style::projected_icon(bounds);
        let at = |[x, y]: [f32; 2]| point(
            bounds.left() + bounds.size.width * (x / 24.),
            bounds.top() + bounds.size.height * (y / 24.),
        );
        let scale = f32::from(bounds.size.width.min(bounds.size.height)) / 24.;
        for points in &paths {
            let mut path = PathBuilder::stroke(px(1.8 * scale));
            path.move_to(at(points[0]));
            for &p in &points[1..] { path.line_to(at(p)); }
            if let Ok(path) = path.build() { window.paint_path(path, rgb(ink)); }
        }
    }).size_full();
    div().flex_none().size(px(size)).child(icon)
}

/// Coordinates stay in the same 24-unit face, including the outer contour.
pub(super) fn strokes(state: &str) -> Vec<Vec<[f32; 2]>> {
    let ring = || (0..=32).map(|i| {
        let angle = i as f32 * std::f32::consts::TAU / 32.;
        [12. + angle.cos() * 9., 12. + angle.sin() * 9.]
    }).collect::<Vec<_>>();
    match state {
        "in_progress" => vec![ring(), vec![[10., 8.], [16., 12.], [10., 16.], [10., 8.]]],
        "completed" => vec![ring(), vec![[7.5, 12.], [10.5, 15.], [16.5, 9.]]],
        "waiting" => vec![ring(), vec![[9., 8.], [9., 16.]], vec![[15., 8.], [15., 16.]]],
        "blocked" => vec![
            vec![[8., 3.], [16., 3.], [21., 8.], [21., 16.], [16., 21.],
                [8., 21.], [3., 16.], [3., 8.], [8., 3.]],
            vec![[12., 7.], [12., 13.]], vec![[12., 15.5], [12., 17.]],
        ],
        "cancelled" => vec![ring(), vec![[8.5, 8.5], [15.5, 15.5]], vec![[15.5, 8.5], [8.5, 15.5]]],
        "deleted" => vec![ring(), vec![[7., 17.], [17., 7.]]],
        _ => vec![ring(), vec![[8., 12.], [16., 12.]]],
    }
}
