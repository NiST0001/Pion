//! Deterministic GPU glass and procedural backdrop for the native windows.
//! The GPUI host, backend connections and configuration are independent.
pub mod gpu_types;
pub mod glass_surface;
pub mod ui_material;
mod ui_style;
pub mod interaction;
pub mod panel;
pub mod appearance;
mod control_spec;
mod panel_layout;
pub mod ramps;
mod capture;
mod cpu_timings;
mod gpu_timings;
mod image_background;
pub mod dot_matrix;
mod panel_gpu;
pub mod preferences;
#[cfg(target_os = "linux")]
pub mod window;
pub mod renderer;
pub mod scene;
mod antialias;

#[cfg(test)]
mod shader_tests;
#[cfg(test)]
mod reflection_sampling_tests;
#[cfg(test)]
mod global_lamp_sampling_tests;
#[cfg(test)]
mod global_bevel_sampling_tests;
#[cfg(test)]
mod dot_matrix_motion_tests;
#[cfg(test)]
mod glass_tests;
#[cfg(test)]
mod antialias_tests;
