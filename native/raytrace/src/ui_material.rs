//! Layout-owned UI material inputs, in logical coordinates.
use crate::glass_surface::GlassSurface;

/// A local emissive cross with a two-scale outward contour glow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UiEmission {
    pub center: [f32; 2],
    pub viewport: [f32; 2],
    pub rotation: f32,
    /// XY scale applied after rotation around center, in logical coordinates.
    pub scale: [f32; 2],
    pub size: f32,
    pub power: f32,
}

impl UiEmission {
    pub(crate) fn validate(self) -> Result<(), String> {
        if !self.center.into_iter().chain(self.viewport).chain(self.scale).chain([self.rotation, self.size, self.power]).all(f32::is_finite)
            || self.viewport.into_iter().any(|v| v <= 0.0)
            || self.scale.into_iter().any(|v| v <= 0.0)
            || self.size <= 0.0 || self.power < 0.0 {
            return Err("invalid UI emission layout or intensity".into());
        }
        Ok(())
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GpuUiMaterial {
    pub position: [f32; 4],
    pub shape: [f32; 4],
    /// Hot sigma, wide sigma, finite support radius, enabled.
    pub glow: [f32; 4],
    /// Primitive index, XY scale as f32 bits, reserved.
    pub indices: [u32; 4],
}

impl GpuUiMaterial {
    pub(crate) fn from_snapshot(snapshot: UiMaterialSnapshot, button_index: u32) -> Self {
        let mut gpu = Self { position: [0.0; 4], shape: [0.0; 4], glow: [0.0; 4], indices: [button_index, 1.0f32.to_bits(), 1.0f32.to_bits(), 0] };
        if let Some(e) = snapshot.emission {
            gpu.indices[1] = e.scale[0].to_bits();
            gpu.indices[2] = e.scale[1].to_bits();
            let h = e.viewport[1];
            let (sin, cos) = e.rotation.sin_cos();
            gpu.position = [0.8 + (e.center[0] - e.viewport[0]) / h, 0.5 - e.center[1] / h, 0.495, e.size * 0.30 / h];
            // Logical Y points down; the optical plane's Y points up.
            gpu.shape = [cos, -sin, (e.size * 0.06).max(1.0) * 0.5 / h, e.power.min(1.0e4)];
            // Both scales follow the same logical cross; support spans four wide sigmas.
            let hot_sigma = e.size * 0.055 / h;
            let wide_sigma = e.size * 0.15 / h;
            gpu.glow = [hot_sigma, wide_sigma, wide_sigma * 4.0, if e.power > 0.0 { 1.0 } else { 0.0 }];
        }
        gpu
    }
}

/// One additional layout-bound glass surface and optional local emitter.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UiMaterialSnapshot {
    pub glass: Option<GlassSurface>,
    pub emission: Option<UiEmission>,
}

impl UiMaterialSnapshot {
    pub(crate) fn validate(self) -> Result<(), String> {
        if let Some(glass) = self.glass { glass.world_geometry().map_err(str::to_owned)?; }
        if let Some(emission) = self.emission { emission.validate()?; }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_conversion_uses_logical_canvas_and_preserves_index() {
        let empty = GpuUiMaterial::from_snapshot(UiMaterialSnapshot::default(), 17);
        assert_eq!(empty.position, [0.0; 4]);
        assert_eq!(empty.shape, [0.0; 4]);
        assert_eq!(empty.glow, [0.0; 4]);
        assert_eq!(empty.indices, [17, 1.0f32.to_bits(), 1.0f32.to_bits(), 0]);
        let snapshot = UiMaterialSnapshot { glass: None, emission: Some(UiEmission {
            center: [400.0, 300.0], viewport: [800.0, 600.0], rotation: 0.0, scale: [1.0, 1.0],
            size: 100.0, power: 20_000.0,
        }) };
        let gpu = GpuUiMaterial::from_snapshot(snapshot, u32::MAX);
        assert!((gpu.position[0] - (0.8 - 400.0 / 600.0)).abs() < 1e-6);
        assert_eq!(gpu.position[1], 0.0);
        assert_eq!(gpu.position[2], 0.495);
        assert!((gpu.position[3] - 30.0 / 600.0).abs() < 1.0e-6);
        assert_eq!(gpu.shape, [1.0, 0.0, 3.0 / 600.0, 10_000.0]);
        assert!((gpu.glow[0] - 5.5 / 600.0).abs() < 1.0e-6);
        assert!((gpu.glow[1] - 15.0 / 600.0).abs() < 1.0e-6);
        assert!((gpu.glow[2] - 60.0 / 600.0).abs() < 1.0e-6);
        assert_eq!(gpu.glow[3], 1.0);
        let mut dark = snapshot;
        dark.emission.as_mut().unwrap().power = 0.0;
        let dark_gpu = GpuUiMaterial::from_snapshot(dark, 7);
        assert_eq!(dark_gpu.shape[3], 0.0);
        assert_eq!(dark_gpu.glow[3], 0.0);
        let mut rotated = snapshot;
        rotated.emission.as_mut().unwrap().rotation = 0.3;
        rotated.emission.as_mut().unwrap().scale = [1.2, 0.8];
        let gpu = GpuUiMaterial::from_snapshot(rotated, 7);
        assert!(gpu.shape[0] > 0.0 && gpu.shape[1] < 0.0, "GPUI and world rotation must share the same geometry");
        assert_eq!(gpu.indices, [7, 1.2f32.to_bits(), 0.8f32.to_bits(), 0]);
        assert_eq!(std::mem::size_of::<GpuUiMaterial>(), 64);
    }

    #[test]
    fn validates_emission_and_empty_snapshot() {
        assert!(UiMaterialSnapshot::default().validate().is_ok());
        let mut emission = UiEmission { center: [12.0, 30.0], viewport: [800.0, 600.0], rotation: 0.0, scale: [1.0, 1.0], size: 16.0, power: 0.0 };
        assert!(emission.validate().is_ok());
        for invalid in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            emission.scale = [1.0, invalid];
            assert!(emission.validate().is_err());
        }
        emission.scale = [1.0, 1.0];
        emission.power = f32::NAN;
        assert!(emission.validate().is_err());
        emission.power = 1.0;
        emission.viewport[1] = 0.0;
        assert!(emission.validate().is_err());
    }
}
