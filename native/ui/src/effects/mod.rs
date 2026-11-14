//! Renderer-independent procedural effects and host-driven animation state.

pub mod appearance;
pub mod curve;
pub mod fog;
pub mod geometry;
pub mod glow;
pub mod light;
pub mod motion;
pub mod particle;
pub mod scene;
pub mod tidal;

#[cfg(test)]
mod scene_tests;
