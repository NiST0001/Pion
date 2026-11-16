//! Local, unshadowed single-scattering source estimate for the fog medium.
//!
//! Emissive power is deposited trilinearly on fixed 0.025 world-unit grid nodes,
//! then splatted within 0.105 units using a 0.006 near-source softening radius.
//! This local single-scattering approximation has no source visibility or shadows;
//! density is independent of illumination and comes from 3D Gaussian patches.
use crate::gpu_types::{GpuMaterial, GpuPrimitive, CAPSULE, SPHERE};

#[derive(Clone, Copy, Debug, PartialEq)]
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
    scratch: LightScratch,
}

const MIN: [f32; 3] = [-0.82, -0.52, -0.12];
const SIZE: [f32; 3] = [1.64, 1.04, 0.24];
const DIMS: [u32; 3] = [80, 50, 12];
const CELL: f64 = 0.025;
const SUPPORT: f64 = 0.105;
const SOFTENING: f64 = 0.006;

struct LightScratch {
    min: [i64; 3],
    dims: [usize; 3],
    cells: Vec<[f64; 3]>,
    occupied: Vec<bool>,
    active: Vec<usize>,
}

impl LightScratch {
    fn new() -> Self {
        let min = std::array::from_fn(|i| ((MIN[i] as f64 - SUPPORT - CELL) / CELL).floor() as i64);
        let max = std::array::from_fn::<_, 3, _>(|i| (((MIN[i] + SIZE[i]) as f64 + SUPPORT + CELL) / CELL).floor() as i64 + 1);
        let dims = std::array::from_fn(|i| (max[i] - min[i] + 1) as usize);
        let len = dims.iter().product();
        Self { min, dims, cells: vec![[0.0; 3]; len], occupied: vec![false; len], active: Vec::new() }
    }

    // X-major order matches the old lexicographic key traversal.
    fn index(&self, key: [i64; 3]) -> usize {
        let p = std::array::from_fn::<_, 3, _>(|i| (key[i] - self.min[i]) as usize);
        debug_assert!((0..3).all(|i| p[i] < self.dims[i]));
        (p[0] * self.dims[1] + p[1]) * self.dims[2] + p[2]
    }

    fn key(&self, index: usize) -> [i64; 3] {
        [self.min[0] + (index / (self.dims[1] * self.dims[2])) as i64,
         self.min[1] + (index / self.dims[2] % self.dims[1]) as i64,
         self.min[2] + (index % self.dims[2]) as i64]
    }

    fn clear(&mut self) {
        for index in self.active.drain(..) {
            self.cells[index] = [0.0; 3];
            self.occupied[index] = false;
        }
    }
}

impl FogVolume {
    pub fn build(primitives: &[GpuPrimitive], materials: &[GpuMaterial], patches: &[FogDensity]) -> Self {
        let mut volume = Self {
            min: MIN,
            size: SIZE,
            dimensions: DIMS,
            texels: vec![[0.0; 4]; (DIMS[0] * DIMS[1] * DIMS[2]) as usize],
            scratch: LightScratch::new(),
        };
        volume.update_density(patches);
        volume.update_lighting(primitives, materials);
        volume
    }

    pub fn update_density(&mut self, patches: &[FogDensity]) {
        let valid_patches: Vec<_> = patches.iter().filter(|p| {
            p.density.is_finite() && p.density > 0.0
                && p.center.iter().all(|v| v.is_finite())
                && p.radius.iter().all(|v| v.is_finite() && *v > 0.0)
        }).collect();
        let axes: Vec<_> = valid_patches.iter().map(|patch| {
            let axes: [Vec<f64>; 3] = std::array::from_fn(|axis| {
                (0..self.dimensions[axis]).map(|v| {
                    let position = self.min[axis] as f64 + (v as f64 + 0.5) * self.size[axis] as f64 / self.dimensions[axis] as f64;
                    let d = (position - patch.center[axis] as f64) / patch.radius[axis] as f64;
                    (-0.5 * d * d).exp()
                }).collect()
            });
            (patch.density as f64, axes)
        }).collect();
        for z in 0..self.dimensions[2] {
            for y in 0..self.dimensions[1] {
                for x in 0..self.dimensions[0] {
                    let density: f64 = axes.iter().map(|(d, a)| d * a[0][x as usize] * a[1][y as usize] * a[2][z as usize]).sum();
                    let index = self.index(x, y, z);
                    self.texels[index][3] = density as f32;
                }
            }
        }
    }

    pub fn update_lighting(&mut self, primitives: &[GpuPrimitive], materials: &[GpuMaterial]) {
        for texel in &mut self.texels { texel[..3].fill(0.0); }
        self.scratch.clear();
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
                            let index = self.scratch.index(key);
                            if !self.scratch.occupied[index] {
                                self.scratch.occupied[index] = true;
                                self.scratch.active.push(index);
                            }
                            for i in 0..3 { self.scratch.cells[index][i] += power[i] * weight; }
                        }
                    }
                }
            }
        }
        self.scratch.active.sort_unstable();
        let positions: [Vec<f64>; 3] = std::array::from_fn(|axis| {
            (0..self.dimensions[axis]).map(|v| self.min[axis] as f64 + (v as f64 + 0.5) * self.size[axis] as f64 / self.dimensions[axis] as f64).collect()
        });
        for &cell_index in &self.scratch.active {
            let power = self.scratch.cells[cell_index];
            let center = self.scratch.key(cell_index).map(|v| v as f64 * CELL);
            let mut lo = [0_u32; 3];
            let mut hi = [0_u32; 3];
            for axis in 0..3 {
                let step = SIZE[axis] as f64 / DIMS[axis] as f64;
                lo[axis] = (((center[axis] - SUPPORT - MIN[axis] as f64) / step - 0.5).ceil() as i64).clamp(0, DIMS[axis] as i64) as u32;
                hi[axis] = (((center[axis] + SUPPORT - MIN[axis] as f64) / step - 0.5).floor() as i64 + 1).clamp(0, DIMS[axis] as i64) as u32;
            }
            let mut squared = [[0.0_f64; 80]; 3];
            for axis in 0..3 {
                for v in lo[axis]..hi[axis] {
                    squared[axis][v as usize] = (positions[axis][v as usize] - center[axis]).powi(2);
                }
            }
            for z in lo[2]..hi[2] {
                for y in lo[1]..hi[1] {
                    for x in lo[0]..hi[0] {
                        let d2 = squared[0][x as usize] + squared[1][y as usize] + squared[2][z as usize];
                        if d2 >= SUPPORT * SUPPORT { continue; }
                        let falloff = (1.0 - d2 / (SUPPORT * SUPPORT)).powi(2);
                        let scale = falloff / (16.0 * std::f64::consts::PI * d2.max(SOFTENING * SOFTENING));
                        let index = self.index(x, y, z);
                        for i in 0..3 {
                            self.texels[index][i] += (power[i] * scale) as f32;
                        }
                    }
                }
            }
        }
    }

    fn index(&self, x: u32, y: u32, z: u32) -> usize {
        ((z * self.dimensions[1] + y) * self.dimensions[0] + x) as usize
    }

    #[cfg(test)]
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
    fn updates_preserve_other_channel_and_replace_previous_light() {
        let mut p = GpuPrimitive { a: [-0.01, 0.0, 0.0, 0.01], b: [0.01, 0.0, 0.0, 1.0], data: [CAPSULE, 0, 0, 0] };
        let mut m = material([0.2, 1.0, 0.4], 0.5);
        let mut v = FogVolume::build(&[p], &[m], &[patch()]);
        let first = v.texels.clone();
        v.update_lighting(&[p], &[m]);
        assert_eq!(v.texels, first);
        p.a[0] += 0.04;
        p.a[3] *= 2.0;
        m.emission[3] = 0.8;
        v.update_lighting(&[p], &[m]);
        assert_eq!(v.texels, FogVolume::build(&[p], &[m], &[patch()]).texels);
        assert!(v.texels.iter().zip(&first).any(|(a, b)| a[..3] != b[..3]));
        assert!(v.texels.iter().zip(&first).all(|(a, b)| a[3].to_bits() == b[3].to_bits()));
        let rgb = v.texels.clone();
        let mut other = patch();
        other.center[0] = 0.1;
        v.update_density(&[other]);
        assert!(v.texels.iter().zip(&rgb).all(|(a, b)| a[..3] == b[..3]));
        assert!(v.texels.iter().zip(&rgb).any(|(a, b)| a[3] != b[3]));
        v.update_lighting(&[], &[]);
        assert!(v.texels.iter().all(|t| t[..3] == [0.0; 3]));
    }

    #[test]
    fn optimized_matches_direct_sphere_and_gaussian_reference() {
        let mut p = sphere();
        p.a[..3].copy_from_slice(&[0.003, -0.007, 0.011]);
        let m = material([2.0, 0.5, 1.0], 1.0);
        let density = patch();
        let volume = FogVolume::build(&[p], &[m], &[density]);
        let center = [p.a[0] as f64, p.a[1] as f64, p.a[2] as f64];
        let base = center.map(|v| (v / CELL).floor() as i64);
        let frac = std::array::from_fn::<_, 3, _>(|i| center[i] / CELL - base[i] as f64);
        let area = 4.0 * std::f64::consts::PI * (p.a[3] as f64).powi(2);
        for z in 0..DIMS[2] { for y in 0..DIMS[1] { for x in 0..DIMS[0] {
            let pos = volume.position([x, y, z]);
            let d2: f64 = (0..3).map(|i| ((pos[i] - density.center[i] as f64) / density.radius[i] as f64).powi(2)).sum();
            let expected_density = (density.density as f64 * (-0.5 * d2).exp()) as f32;
            let texel = volume.texels[volume.index(x, y, z)];
            assert!((texel[3] - expected_density).abs() <= 1e-6);
            let mut expected = [0.0_f32; 3];
            for dx in 0..=1 { for dy in 0..=1 { for dz in 0..=1 {
                let corner = [dx, dy, dz];
                let weight: f64 = (0..3).map(|i| if corner[i] == 0 { 1.0 - frac[i] } else { frac[i] }).product();
                let d2: f64 = (0..3).map(|i| (pos[i] - (base[i] + corner[i]) as f64 * CELL).powi(2)).sum();
                let q = d2.sqrt() / SUPPORT;
                if q >= 1.0 { continue; }
                let scale = (1.0 - q * q).powi(2) / (16.0 * std::f64::consts::PI * d2.max(SOFTENING * SOFTENING));
                for i in 0..3 { expected[i] += (m.emission[i] as f64 * area * weight * scale) as f32; }
            } } }
            for i in 0..3 { assert!((texel[i] - expected[i]).abs() <= 1e-6 * (1.0 + expected[i])); }
        } } }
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
        let v = FogVolume { min: MIN, size: SIZE, dimensions: [2, 1, 1], texels: vec![[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0]], scratch: LightScratch::new() };
        let bytes = v.half_bytes();
        assert_eq!(bytes.len(), 16);
        assert_eq!(&bytes[0..2], &[0, 0x3c]);
        assert_eq!(&bytes[10..12], &[0, 0x3c]);
    }
}
