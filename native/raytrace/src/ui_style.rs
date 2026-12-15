//! Private UI optics and coating uniform shared by the lens and resolve.
use crate::{scene::{GLASS_REFLECTANCE_DEFAULT, GLASS_ROUGHNESS_DEFAULT}, ui_material::UiLightSpans};

/// Red and blue offset the existing green IOR by minus/plus this half-spread.
/// A strength of 0.5 gives a red–blue separation of 0.020.
pub(crate) fn dispersion_ior_delta(strength: f32) -> f32 {
    0.020 * strength
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GpuUiAppearance {
    /// Linear RGB coating tint and display opacity.
    pub coating: [f32; 4],
    /// Reflection strength, reflection roughness, transmission blur sigma, enabled (0 or 1).
    pub optical: [f32; 4],
    /// Transmission gain, render pixels per logical pixel, composer chamfer flag, IOR half-spread.
    pub extra: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GpuUiStyle {
    /// Primitive indices for slots 2 and 3 (sidebar and topbar); u32::MAX means absent.
    /// Z: span width (0 = full table). W: largest active logical pixel, f32 bits.
    pub indices: [u32; 4],
    // Resolve span boxes for large finite-light tables.
    light_span_bounds: [[f32; 4]; 4],
    /// Composer, attachment, sidebar, topbar (IDs 3000..=3003).
    pub appearances: [GpuUiAppearance; 4],
    /// Linear Cross RGB and reciprocal logical viewport height.
    pub emission_color: [f32; 4],
}
impl GpuUiStyle {
    pub(crate) fn new(sidebar_idx: u32, topbar_idx: u32) -> Self {
        Self {
            indices: [sidebar_idx, topbar_idx, 0, 0],
            light_span_bounds: [[0.0; 4]; 4],
            appearances: [GpuUiAppearance {
                coating: [1.0, 1.0, 1.0, 0.0],
                optical: [GLASS_REFLECTANCE_DEFAULT, GLASS_ROUGHNESS_DEFAULT, 0.0, 1.0],
                extra: [1.0, 1.0, 0.0, 0.0],
            }; 4],
            emission_color: [1.0; 4],
        }
    }

    pub(crate) fn set_light_spans(&mut self, spans: UiLightSpans) {
        self.indices[2] = spans.width;
        self.indices[3] = spans.max_pixel.to_bits();
        self.light_span_bounds = spans.bounds;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn dispersion_strength_packs_a_bounded_ior_half_spread() {
        use crate::panel::{Control, PanelValues};
        let range = Control::GLASS_DISPERSION_RANGE;
        assert_eq!(dispersion_ior_delta(*range.start()).to_bits(), 0);
        assert_eq!(dispersion_ior_delta(*range.end()), 0.020);
        assert_eq!(2.0 * dispersion_ior_delta(PanelValues::default().glass_dispersion), 0.040);
    }

    #[test]
    fn optical_layout_matches_shared_wgsl() {
        assert_eq!(size_of::<GpuUiAppearance>(), 48);
        assert_eq!(size_of::<GpuUiStyle>(), 288);
        assert_eq!(offset_of!(GpuUiStyle, indices), 0);
        assert_eq!(offset_of!(GpuUiStyle, light_span_bounds), 16);
        assert_eq!(offset_of!(GpuUiStyle, appearances), 80);
        assert_eq!(offset_of!(GpuUiStyle, emission_color), 272);
    }

    #[test]
    fn indices_and_appearances_are_independent() {
        let mut style = GpuUiStyle::new(17, u32::MAX);
        assert_eq!(style.indices, [17, u32::MAX, 0, 0]);
        assert_eq!(GpuUiStyle::new(u32::MAX, 23).indices, [u32::MAX, 23, 0, 0]);
        assert_eq!(style.light_span_bounds, [[0.0; 4]; 4]);
        let spans = UiLightSpans { width: 3, max_pixel: 0.01, bounds: [[-1.0, -2.0, 3.0, 4.0]; 4] };
        style.set_light_spans(spans);
        assert_eq!(style.indices, [17, u32::MAX, 3, 0.01_f32.to_bits()]);
        assert_eq!(style.light_span_bounds, spans.bounds);
        assert_eq!(style.appearances[0].optical, [GLASS_REFLECTANCE_DEFAULT, GLASS_ROUGHNESS_DEFAULT, 0.0, 1.0]);
        style.appearances[2].extra[0] = 2.0;
        assert_eq!(style.appearances[3].extra, [1.0, 1.0, 0.0, 0.0]);
        assert_eq!(style.emission_color, [1.0; 4]);
    }
}
