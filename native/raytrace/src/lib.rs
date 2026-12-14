//! Deterministic GPU glass and procedural backdrop for the GPUI host.
//! The GPUI host, backend connections and configuration are independent.
pub mod gpu_types;
pub mod glass_surface;
pub mod ui_material;
mod ui_style;
pub mod panel;
pub mod appearance;
mod control_spec;
pub mod panel_layout;
pub mod ramps;
#[cfg(test)]
mod capture;
mod gpu_timings;
mod image_background;
pub mod dot_matrix;
pub mod landscape;
pub mod preferences;
pub mod renderer;
pub mod scene;
mod antialias;

#[cfg(test)]
mod shader_tests;
#[cfg(test)]
mod dot_matrix_motion_tests;
#[cfg(test)]
mod glass_tests;
#[cfg(test)]
mod antialias_tests;
