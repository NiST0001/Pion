//! CPU/WGSL ABI. Every member occupies a complete 16-byte lane.
use bytemuck::{Pod, Zeroable};

pub const SPHERE: u32 = 0;
pub const CAPSULE: u32 = 1;
pub const ROUNDED_BOX: u32 = 2;
/// A beveled circular extrusion with independent X/Y radii.
pub const ELLIPSE_GLASS: u32 = 3;
/// Maximum supported depth of the validated CPU scene BVH.
pub const BVH_STACK: usize = 64;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GpuPrimitive {
    /// Sphere: center/radius; capsule: start/radius; glass: center/XY corner radius
    /// (ellipse: the smaller XY radius).
    pub a: [f32; 4],
    /// Capsule end and sheet flag (0 ordinary, 1 XY sheet); box half extents/edge width.
    pub b: [f32; 4],
    /// Kind, material index, CPU emitter flag, stable object ID.
    pub data: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GpuMaterial {
    /// Linear base RGB, perceptual roughness (glass: reflection only).
    pub base: [f32; 4],
    /// Linear emitted radiance RGB; sheet opacity in W, otherwise reserved.
    pub emission: [f32; 4],
    /// X reserved; transmission and IOR in YZ. W stores UI reflection strength
    /// for CPU scene controls (non-UI materials keep the legacy F0 slot).
    pub optical: [f32; 4],
    /// Beer-Lambert absorption RGB; W reserved.
    pub absorption: [f32; 4],
}

/// Flat CPU scene BVH record; retained for scene validation and refit.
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
/// CPU scene emitter record for an existing sphere, with matching material emission.
pub struct GpuLight {
    /// Primitive center and radius.
    pub position_radius: [f32; 4],
    /// The same emitted radiance as the primitive's material.
    pub emission: [f32; 4],
    /// Actual primitive index AFTER BVH permutation, then reserved lanes.
    pub meta: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct GpuUniforms {
    /// Frame width and height; ZW reserved.
    pub viewport: [u32; 4],
    /// X scene exposure multiplier; Y attachment source attenuation;
    /// ZW effective global reflection exposure EV / signed attenuation.
    pub look: [f32; 4],
    /// Raw reflection exposure EV for glass 3000..3003; zero is identity.
    /// Historical field name retained for the fixed 176-byte uniform ABI.
    pub background: [f32; 4],
    /// Primitive count; YZ reserved. W: bit 0 manual sRGB encode, bit 1 SDR media.
    pub counts: [u32; 4],
    pub reserved0: [[u32; 4]; 2],
    /// X glass 3003 reflection attenuation; Y transient glass logical viewport height;
    /// display sharpening and AA strength in ZW.
    pub quality: [f32; 4],
    pub reserved1: [u32; 4],
    /// X reserved; AA contrast threshold, AA radius and AA enabled in YZW.
    pub post: [f32; 4],
    /// Chat IOR half-spread, Lower popup owner, its Frost sigma, replay Frost band bits (1/2).
    pub glass_optics: [f32; 4],
    /// Preserves the byte offset of packed chat records.
    /// X global blur quality (1/2/3 → 4/8/16 positive-weight taps);
    /// YZW glass 3000..3002 raw signed reflection attenuation.
    pub reserved2: [f32; 4],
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
        assert_eq!(std::mem::offset_of!(GpuUniforms, quality), 96);
        assert_eq!(std::mem::offset_of!(GpuUniforms, post), 128);
        assert_eq!(std::mem::offset_of!(GpuUniforms, glass_optics), 144);
        assert_eq!(std::mem::offset_of!(GpuUniforms, reserved2), 160);
    }
}
