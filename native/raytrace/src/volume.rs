//! Local, unshadowed single-scattering source estimate for the fog medium.
//!
//! Emissive power is deposited trilinearly on fixed 0.025 world-unit grid nodes,
//! then splatted within 0.105 units using a 0.006 near-source softening radius.
//! This local single-scattering approximation has no source visibility or shadows;
//! density is independent of illumination and comes from 3D Gaussian patches.
use std::collections::BTreeMap;

use crate::gpu_types::{GpuMaterial, GpuPrimitive, CAPSULE, SPHERE};

#[derive(Clone, Copy, Debug)]
pub struct FogDensity {
    pub center: [f32; 3],
    pub radius: [f32; 3],
    pub density: f32,
}

pub struct FogVolume {
    pub min: [f32; 3],
    pub size: [f32; 3],
    pub dimensions: [u32; 3],
    /// X-fastest, RGB mean incident radiance and independent density in A.
    pub texels: Vec<[f32; 4]>,
}

const MIN: [f32; 3] = [-0.82, -0.52, -0.12];
const SIZE: [f32; 3] = [1.64, 1.04, 0.24];
const DIMS: [u32; 3] = [80, 50, 12];
const CELL: f64 = 0.025;
const SUPPORT: f64 = 0.105;
const SOFTENING: f64 = 0.006;

impl FogVolume {
    pub fn build(primitives: &[GpuPrimitive], materials: &[GpuMaterial], patches: &[FogDensity]) -> Self {
        let mut volume = Self {
            min: MIN,
            size: SIZE,
            dimensions: DIMS,
            texels: vec![[0.0; 4]; (DIMS[0] * DIMS[1] * DIMS[2]) as usize],
        };
        let valid_patches: Vec<_> = patches.iter().filter(|p| {
            p.density.is_finite() && p.density > 0.0
                && p.center.iter().all(|v| v.is_finite())
                && p.radius.iter().all(|v| v.is_finite() && *v > 0.0)
        }).collect();
        for z in 0..DIMS[2] {
            for y in 0..DIMS[1] {
                for x in 0..DIMS[0] {
                    let position = volume.position([x, y, z]);
                    let mut density = 0.0_f64;
                    for patch in &valid_patches {
                        let mut squared = 0.0;
                        for axis in 0..3 {
                            let d = (position[axis] - patch.center[axis] as f64) / patch.radius[axis] as f64;
                            squared += d * d;
                        }
                        density += patch.density as f64 * (-0.5 * squared).exp();
                    }
                    let index = volume.index(x, y, z);
                    volume.texels[index][3] = density as f32;
                }
            }
        }

        let mut cells: BTreeMap<[i64; 3], [f64; 3]> = BTreeMap::new();
        for primitive in primitives {
            let Some(material) = materials.get(primitive.data[1] as usize) else { continue };
            if !primitive.a.iter().all(|v| v.is_finite()) || primitive.a[3] <= 0.0
                || !material.emission[..3].iter().all(|v| v.is_finite() && *v >= 0.0) {
                continue;
            }
            let radius = primitive.a[3] as f64;
            let start = [primitive.a[0] as f64, primitive.a[1] as f64, primitive.a[2] as f64];
            let (end, area, count, opacity) = match primitive.data[0] {
                SPHERE => (start, 4.0 * std::f64::consts::PI * radius * radius, 1, 1.0),
                CAPSULE => {
                    if !primitive.b.iter().all(|v| v.is_finite()) { continue; }
                    let end = [primitive.b[0] as f64, primitive.b[1] as f64, primitive.b[2] as f64];
                    let length = ((end[0]-start[0]).powi(2) + (end[1]-start[1]).powi(2) + (end[2]-start[2]).powi(2)).sqrt();
                    let opacity = if primitive.b[3] == 1.0 {
                        if !material.emission[3].is_finite() { continue; }
                        material.emission[3].clamp(0.0, 1.0) as f64
                    } else { 1.0 };
                    let area = if primitive.b[3] == 1.0 {
                        4.0 * radius * length
                    } else {
                        2.0 * std::f64::consts::PI * radius * length + 4.0 * std::f64::consts::PI * radius * radius
                    };
                    (end, area, 3, opacity)
                }
                _ => continue,
            };
            let power = std::array::from_fn::<_, 3, _>(|i| material.emission[i] as f64 * area * opacity / count as f64);
            if power.iter().all(|v| *v == 0.0) { continue; }
            for sample in 0..count {
                let t = (sample as f64 + 0.5) / count as f64;
                let position = std::array::from_fn::<_, 3, _>(|i| start[i] + (end[i] - start[i]) * t);
                // Out-of-support samples cannot affect the texture and need no cell.
                if (0..3).any(|i| position[i] < MIN[i] as f64 - SUPPORT - CELL || position[i] > (MIN[i] + SIZE[i]) as f64 + SUPPORT + CELL) { continue; }
                let base = position.map(|v| (v / CELL).floor() as i64);
                let fraction = std::array::from_fn::<_, 3, _>(|i| position[i] / CELL - base[i] as f64);
                for dz in 0..=1 {
                    for dy in 0..=1 {
                        for dx in 0..=1 {
                            let corner = [dx, dy, dz];
                            let weight: f64 = (0..3).map(|i| if corner[i] == 0 { 1.0 - fraction[i] } else { fraction[i] }).product();
                            if weight == 0.0 { continue; }
                            let key = std::array::from_fn(|i| base[i] + corner[i]);
                            let cell = cells.entry(key).or_default();
                            for i in 0..3 { cell[i] += power[i] * weight; }
                        }
                    }
                }
            }
        }
        for (key, power) in &cells {
            let center = key.map(|v| v as f64 * CELL);
            let mut lo = [0_u32; 3];
            let mut hi = [0_u32; 3];
            for axis in 0..3 {
                let step = SIZE[axis] as f64 / DIMS[axis] as f64;
                lo[axis] = (((center[axis] - SUPPORT - MIN[axis] as f64) / step - 0.5).ceil() as i64).clamp(0, DIMS[axis] as i64) as u32;
                hi[axis] = (((center[axis] + SUPPORT - MIN[axis] as f64) / step - 0.5).floor() as i64 + 1).clamp(0, DIMS[axis] as i64) as u32;
            }
            for z in lo[2]..hi[2] {
                for y in lo[1]..hi[1] {
                    for x in lo[0]..hi[0] {
                        let position = volume.position([x, y, z]);
                        let d2: f64 = (0..3).map(|i| (position[i] - center[i]).powi(2)).sum();
                        let q = d2.sqrt() / SUPPORT;
                        if q >= 1.0 { continue; }
                        let falloff = (1.0 - q * q).powi(2);
                        let scale = falloff / (16.0 * std::f64::consts::PI * d2.max(SOFTENING * SOFTENING));
                        let index = volume.index(x, y, z);
                        for i in 0..3 {
                            volume.texels[index][i] += (power[i] * scale) as f32;
                        }
                    }
                }
            }
        }
        volume
    }

    fn index(&self, x: u32, y: u32, z: u32) -> usize {
        ((z * self.dimensions[1] + y) * self.dimensions[0] + x) as usize
    }

    fn position(&self, voxel: [u32; 3]) -> [f64; 3] {
        std::array::from_fn(|i| self.min[i] as f64 + (voxel[i] as f64 + 0.5) * self.size[i] as f64 / self.dimensions[i] as f64)
    }

    /// Rgba16Float native lane order, little-endian bytes. The finite 65504 cap
    /// is the binary16 storage limit, applied only at serialization.
    pub fn half_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.texels.len() * 8);
        for texel in &self.texels {
            for &value in texel {
                bytes.extend_from_slice(&half(value).to_le_bytes());
            }
        }
        bytes
    }
}

// Round to nearest, ties to even. Invalid/negative inputs become zero; positive
// overflow saturates at the largest finite half instead of encoding infinity.
fn half(value: f32) -> u16 {
    if value.is_nan() || value <= 0.0 { return 0; }
    if value >= 65504.0 { return 0x7bff; }
    let bits = value.to_bits();
    let exponent = ((bits >> 23) & 0xff) as i32 - 127;
    let mantissa = (bits & 0x7fffff) | 0x800000;
    if exponent < -25 { return 0; }
    if exponent < -14 {
        let shift = (-exponent - 1) as u32;
        let base = mantissa >> shift;
        let remainder = mantissa & ((1 << shift) - 1);
        let halfway = 1 << (shift - 1);
        return (base + u32::from(remainder > halfway || (remainder == halfway && base & 1 != 0))) as u16;
    }
    let base = ((exponent + 15) as u32) << 10 | ((bits & 0x7fffff) >> 13);
    let remainder = bits & 0x1fff;
    (base + u32::from(remainder > 0x1000 || (remainder == 0x1000 && base & 1 != 0))) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn material(rgb: [f32; 3], alpha: f32) -> GpuMaterial {
        GpuMaterial { base: [0.0; 4], emission: [rgb[0], rgb[1], rgb[2], alpha], optical: [0.0; 4], absorption: [0.0; 4] }
    }
    fn sphere() -> GpuPrimitive {
        GpuPrimitive { a: [0.0, 0.0, 0.0, 0.01], b: [0.0; 4], data: [SPHERE, 0, 0, 0] }
    }
    fn patch() -> FogDensity {
        FogDensity { center: [0.0; 3], radius: [0.1, 0.1, 0.04], density: 1.0 }
    }
    #[test]
    fn density_has_no_self_emission() {
        let v = FogVolume::build(&[], &[], &[patch()]);
        assert!(v.texels.iter().any(|t| t[3] > 0.0));
        assert!(v.texels.iter().all(|t| t[..3] == [0.0; 3]));
    }
    #[test]
    fn different_sources_add_linearly_and_repeat_exactly() {
        let mut a = sphere();
        a.a[0] = 0.003;
        let mut b = sphere();
        b.a[0] = 0.019;
        b.a[1] = 0.007;
        b.data[1] = 1;
        let materials = [material([2.0, 0.1, 0.25], 0.0), material([0.1, 1.0, 3.0], 0.0)];
        let va = FogVolume::build(&[a], &materials, &[]);
        let vb = FogVolume::build(&[b], &materials, &[]);
        let both = FogVolume::build(&[a, b], &materials, &[]);
        let repeat = FogVolume::build(&[a, b], &materials, &[]);
        assert_eq!(both.texels, repeat.texels);
        assert!(va.texels.iter().zip(&vb.texels).any(|(a, b)| a[0] > 0.0 && b[1] > 0.0));
        for ((a, b), sum) in va.texels.iter().zip(&vb.texels).zip(&both.texels) {
            for i in 0..3 { assert!((sum[i] - (a[i] + b[i])).abs() <= 1e-6 * (1.0 + sum[i])); }
        }
    }
    #[test]
    fn thin_coverage_and_rgb_are_respected() {
        let p = GpuPrimitive { a: [-0.01, 0.0, 0.0, 0.01], b: [0.01, 0.0, 0.0, 1.0], data: [CAPSULE, 0, 0, 0] };
        let dark = FogVolume::build(&[p], &[material([0.0, 1.0, 0.0], 0.0)], &[patch()]);
        let black = FogVolume::build(&[p], &[material([0.0; 3], 1.0)], &[patch()]);
        let half = FogVolume::build(&[p], &[material([0.0, 1.0, 0.0], 0.5)], &[patch()]);
        let lit = FogVolume::build(&[p], &[material([0.0, 1.0, 0.0], 1.0)], &[patch()]);
        assert!(lit.texels.iter().any(|t| t[1] > 0.0 && t[3] > 0.0));
        for (((d, b), h), l) in dark.texels.iter().zip(&black.texels).zip(&half.texels).zip(&lit.texels) {
            assert_eq!(d[..3], [0.0; 3]);
            assert_eq!(b[..3], [0.0; 3]);
            assert_eq!(l[0], 0.0);
            assert_eq!(l[2], 0.0);
            assert!((2.0 * h[1] - l[1]).abs() <= 1e-6 * (1.0 + l[1]));
            assert_eq!([d[3], b[3], h[3]], [l[3]; 3]);
        }
        // A capsule with identical sample positions has the analytic area ratio.
        let mut cap = p;
        cap.b[3] = 0.0;
        let cap_field = FogVolume::build(&[cap], &[material([0.0, 1.0, 0.0], 1.0)], &[]);
        let r = p.a[3] as f64;
        let length = (p.b[0] as f64 - p.a[0] as f64).abs();
        let ratio = (4.0 * r * length / (2.0 * std::f64::consts::PI * r * length + 4.0 * std::f64::consts::PI * r * r)) as f32;
        for (sheet, capsule) in lit.texels.iter().zip(&cap_field.texels) {
            assert!((sheet[1] - capsule[1] * ratio).abs() <= 1e-6 * (1.0 + sheet[1]));
        }
    }
    #[test]
    fn half_rounding_and_layout() {
        assert_eq!(half(1.0), 0x3c00);
        assert_eq!(half(65504.0), 0x7bff);
        assert_eq!(half(f32::INFINITY), 0x7bff);
        assert_eq!(half(f32::NAN), 0);
        assert_eq!(half(2f32.powi(-24)), 1);
        assert_eq!(half(2f32.powi(-25)), 0);
        assert_eq!(half(f32::from_bits((2f32.powi(-25)).to_bits() + 1)), 1);
        assert_eq!(half(2f32.powi(-14)), 0x0400);
        assert_eq!(half(65503.0), 0x7bff);
        assert_eq!(half(1.0 + 2f32.powi(-11)), 0x3c00);
        let v = FogVolume { min: MIN, size: SIZE, dimensions: [2, 1, 1], texels: vec![[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0]] };
        let bytes = v.half_bytes();
        assert_eq!(bytes.len(), 16);
        assert_eq!(&bytes[0..2], &[0, 0x3c]);
        assert_eq!(&bytes[10..12], &[0, 0x3c]);
    }
}
