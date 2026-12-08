//! Pure RGB effects and host-driven procedural scene data.

pub mod animation;
pub mod scroll;
pub mod sidebar;
pub mod color;
pub mod effects;
pub mod material;
pub mod ramp;
pub mod replay_atlas;
pub mod value_range;
pub use ramp::{RampInterpolation, RampStop, ScalarRamp, MAX_RAMP_STOPS};
pub use value_range::ValueRange;

pub use effects::scene::BackgroundScene;
