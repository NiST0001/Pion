mod cosmic_text_system;
#[cfg(not(target_family = "wasm"))]
mod frame_underlay;
mod wgpu_atlas;
mod wgpu_context;
mod text_outline;
pub use text_outline::{TextOutline, TextOutlineRegion};
mod wgpu_renderer;

pub use cosmic_text_system::*;
#[cfg(not(target_family = "wasm"))]
pub use frame_underlay::{FramePhase, UnderlayFrame, UnderlayRegistration, register_frame_underlay};
pub use wgpu;
pub use wgpu_atlas::*;
pub use wgpu_context::*;
#[cfg(all(
    not(target_family = "wasm"),
    any(test, feature = "bench-support", feature = "test-support")
))]
pub use wgpu_renderer::WgpuHeadlessRenderer;
pub use wgpu_renderer::{GpuContext, WgpuRenderer, WgpuSurfaceConfig};
