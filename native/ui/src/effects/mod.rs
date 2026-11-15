//! Renderer-independent procedural effects and host-driven animation state.

pub mod appearance;
pub mod bezier;
pub mod curve;
pub mod fog;
pub mod geometry;
pub mod glow;
pub mod light;
pub mod light_accumulation;
pub mod motion;
pub mod particle;
pub mod ribbon_surface;
pub mod scene;
pub mod tidal;

#[cfg(test)]
mod scene_tests;
