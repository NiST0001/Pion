//! Pure RGB effects and host-driven procedural backgrounds with optional GPUI drawing.

pub mod color;
pub mod effects;
pub mod material;

pub use effects::scene::BackgroundScene;

#[cfg(feature = "gpui")]
pub mod background;
#[cfg(feature = "gpui")]
pub mod scene_renderer;
#[cfg(feature = "gpui")]
mod mesh;
