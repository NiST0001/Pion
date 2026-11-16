//! Exercise the maintained registration source without the upstream headless GPU test harness.
pub use gpui_wgpu::{TextOutline, WgpuContext, wgpu};
#[path = "../../gpui-wgpu/src/frame_underlay.rs"]
mod frame_underlay;
