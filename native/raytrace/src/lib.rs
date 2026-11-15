//! Standalone, explicitly launched GPU shader ray-tracing experiment.
//! The GPUI host, backend connections and configuration are independent.
pub mod gpu_types;
pub mod interaction;
pub mod panel;
mod panel_layout;
pub mod ramps;
mod ramp_editor;
mod glow_ramp;
mod capture;
mod panel_gpu;
pub mod preferences;
#[cfg(target_os = "linux")]
pub mod window;
pub mod renderer;
pub mod scene;
mod volume;
mod temporal;
mod quality;
mod antialias;

#[cfg(test)]
mod shader_tests;
#[cfg(test)]
mod bloom_tests;
#[cfg(test)]
mod sharpen_tests;
#[cfg(test)]
mod glass_tests;
#[cfg(test)]
mod antialias_tests;
