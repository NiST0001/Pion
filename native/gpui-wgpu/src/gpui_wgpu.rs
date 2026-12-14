mod cosmic_text_system;
#[cfg(not(target_family = "wasm"))]
mod frame_underlay;
#[cfg(not(target_family = "wasm"))]
mod transcript_glass;
mod wgpu_atlas;
mod wgpu_context;
mod text_outline;
mod projected_text;
pub use projected_text::{paint_projected_panel, paint_projected_text, paint_tooltip_cover};
pub use text_outline::{SenderGlow, TextOutline, TitleGlow};
mod wgpu_renderer;

pub use cosmic_text_system::*;
#[cfg(not(target_family = "wasm"))]
pub use frame_underlay::{FramePhase, UnderlayFrame, UnderlayRegistration, register_frame_underlay};
#[cfg(not(target_family = "wasm"))]
pub use transcript_glass::{
    TranscriptGlass, paint_foreground_glass_barrier, paint_sidebar_glass_barrier,
    paint_topbar_glass_body, paint_transcript_glass,
};

// Composer, Topbar, Popup and the sidebar's display-only crop.
const REPLAY_SLOTS: usize = 4;
pub use wgpu;
pub use wgpu_atlas::*;
pub use wgpu_context::*;
#[cfg(all(
    not(target_family = "wasm"),
    any(test, feature = "bench-support", feature = "test-support")
))]
pub use wgpu_renderer::WgpuHeadlessRenderer;
pub use wgpu_renderer::{GpuContext, WgpuRenderer, WgpuSurfaceConfig};
