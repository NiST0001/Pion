//! CPU/WGSL ABI. Every member occupies a complete 16-byte lane.
use bytemuck::{Pod, Zeroable};

pub const SPHERE: u32 = 0;
pub const CAPSULE: u32 = 1;
pub const ROUNDED_BOX: u32 = 2;
/// A beveled circular extrusion with independent X/Y radii.
pub const ELLIPSE_GLASS: u32 = 3;
pub const BVH_STACK: usize = 64;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GpuPrimitive {
    /// Sphere: center/radius; capsule: start/radius; glass: center/XY corner radius
    /// (ellipse: the smaller XY radius).
    pub a: [f32; 4],
    /// Capsule end and sheet flag (0 ordinary, 1 XY sheet); box half extents/edge width.
    pub b: [f32; 4],
    /// kind, material index, sampled-emitter flag, stable object ID.
    pub data: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GpuMaterial {
    /// Linear base RGB, perceptual roughness (glass: reflection only).
    pub base: [f32; 4],
    /// Linear emitted radiance RGB; sheet opacity in W, otherwise reserved.
    pub emission: [f32; 4],
    /// Metallic, transmission probability, IOR, normal F0 override (0 = from IOR).
    pub optical: [f32; 4],
    /// Beer-Lambert absorption RGB; W reserved.
    pub absorption: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GpuBvhNode {
    pub min: [f32; 4],
    pub max: [f32; 4],
    /// Internal: left/right child in lanes 0/1.
    /// Leaf: first contiguous primitive/count in lanes 2/3.
    pub meta: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
/// Sampling record for an existing emissive sphere primitive, with matching material emission.
pub struct GpuLight {
    /// Primitive center and radius.
    pub position_radius: [f32; 4],
    /// The same emitted radiance as the primitive's material.
    pub emission: [f32; 4],
    /// Actual primitive index AFTER BVH permutation, then reserved lanes.
    pub meta: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GpuUniforms {
    /// Frame width/height, glass accumulation progress, maximum path length.
    pub viewport: [u32; 4],
    /// Exposure multiplier, bloom strength, linear bloom threshold, FULL-res sigma.
    pub look: [f32; 4],
    /// Linear environment RGB, requested glass accumulation step (0..16).
    pub background: [f32; 4],
    /// Primitive/node/light counts; manual sRGB encode flag for non-sRGB target.
    pub counts: [u32; 4],
    /// Actual trace sequence, history mode, dynamic history cap, denoise enabled.
    pub temporal: [u32; 4],
    /// Dynamic retention, guide depth tolerance, guide normal threshold, RR variance suppression.
    pub reuse: [f32; 4],
    /// Glass camera samples/frame (0 = absent), RR start (0 = off), display sharpening, AA strength.
    pub quality: [f32; 4],
    /// Linear coating tint RGB and slider opacity; post-tone-map display only.
    pub glass: [f32; 4],
    /// Background blur sigma in trace pixels, AA contrast threshold, AA radius, AA enabled.
    pub post: [f32; 4],
    /// Fog volume world-space minimum, W extinction multiplier.
    pub fog_min: [f32; 4],
    /// Fog volume world-space size, W scattering albedo.
    pub fog_size: [f32; 4],
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wgsl_record_strides() {
        assert_eq!(std::mem::size_of::<GpuPrimitive>(), 48);
        assert_eq!(std::mem::size_of::<GpuBvhNode>(), 48);
        assert_eq!(std::mem::size_of::<GpuLight>(), 48);
        assert_eq!(std::mem::size_of::<GpuMaterial>(), 64);
        assert_eq!(std::mem::size_of::<GpuUniforms>(), 176);
    }
}
