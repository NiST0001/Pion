//! Background elements: a solid fill or a retained, host-timed effect scene.

use std::sync::Arc;
use gpui::{Div, ParentElement, Styled, canvas, div, linear_color_stop, linear_gradient, rgb};
use crate::{effects::{appearance::unit, scene::BackgroundScene}, scene_renderer::SceneRenderer};

pub fn background(base_rgb: u32) -> Div { div().size_full().bg(rgb(base_rgb)) }

pub fn scene_background(scene: Arc<BackgroundScene>, elapsed_seconds: f64) -> Div {
    let mut view = background(scene.backdrop.color);
    if let Some(shade) = scene.backdrop.shade.filter(|shade| shade.angle.is_finite()) {
        view = view.bg(linear_gradient(shade.angle,
            linear_color_stop(rgb(scene.backdrop.color).blend(rgb(0x000000).alpha(unit(shade.opacity))), 0.0),
            linear_color_stop(rgb(scene.backdrop.color), 1.0)));
    }
    view.relative().overflow_hidden().child(canvas(
        |_, _, _| (),
        move |bounds, (), window, _| SceneRenderer::paint(scene.frame(elapsed_seconds), bounds, window),
    ).absolute().inset_0())
}
