//! Deterministic GPU glass and procedural backdrop for the native windows.
//! The GPUI host, backend connections and configuration are independent.
pub mod gpu_types;
pub mod glass_surface;
pub mod ui_material;
mod ui_style;
pub mod interaction;
pub mod panel;
pub mod appearance;
mod panel_layout;
pub mod ramps;
mod ramp_editor;
mod capture;
mod cpu_timings;
mod gpu_timings;
mod background;
mod image_background;
pub mod dot_matrix;
mod dot_bloom;
mod panel_gpu;
pub mod preferences;
#[cfg(target_os = "linux")]
pub mod window;
pub mod renderer;
pub mod scene;
mod volume;
mod fog_flow;
mod fog_flow_clock;
mod antialias;

#[cfg(test)]
mod shader_tests;
#[cfg(test)]
mod glass_tests;
#[cfg(test)]
mod fog_flow_gpu_tests;
#[cfg(test)]
mod antialias_tests;
