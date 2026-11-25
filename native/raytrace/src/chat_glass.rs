//! Bounded descriptor suffix of the existing frame uniform; see chat_glass.wgsl.
use crate::{glass_surface::ChatGlassSurface, gpu_types::GpuUniforms, scene};
use bytemuck::{Pod, Zeroable};

pub(super) const MAX_SURFACES: usize = 64;
const OFFSET: u64 = std::mem::size_of::<GpuUniforms>() as u64;
const MOUNTED_MAX_HALF_Z: f32 = 0.020;
const MOUNTED_HALF_Z_PER_RADIUS: f32 = 0.25;
const MOUNTED_ROLL_PER_RADIUS: f32 = 1.0 / 24.0;
const MOUNTED_REAR_Z: f32 = scene::GLASS_FRONT_Z + 0.005;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
struct Patch {
    center: [f32; 4], // world x/y/z; shape parameter: corner radius, or roll cap for a mounted circle
    half: [f32; 4],   // world XYZ half extents, mounted kind (0 or 1)
    clip: [f32; 4],   // world low x/y, high x/y; independent of the authored shape
}

#[derive(Default, PartialEq)]
pub(super) struct ChatGlass {
    patches: Vec<Patch>,
}

impl ChatGlass {
    pub(super) const UNIFORM_SIZE: u64 = OFFSET +
        (MAX_SURFACES * std::mem::size_of::<Patch>()) as u64;

    pub(super) fn new(surfaces: &[ChatGlassSurface], sidebar_lens: Option<ChatGlassSurface>) -> Result<Self, String> {
        Self::with_depth(surfaces, &[], sidebar_lens)
    }

    pub(super) fn with_depth(surfaces: &[ChatGlassSurface], foreground: &[(ChatGlassSurface, f32)],
        sidebar_lens: Option<ChatGlassSurface>) -> Result<Self, String> {
        if foreground.len() > MAX_SURFACES - sidebar_lens.is_some() as usize ||
            surfaces.len() > MAX_SURFACES - sidebar_lens.is_some() as usize - foreground.len() {
            return Err(format!("chat glass accepts at most {MAX_SURFACES} measured surfaces"));
        }
        let mut patches = Vec::new();
        for (input, mounted, front_z) in surfaces.iter().copied().map(|s| (s, false, None))
            .chain(foreground.iter().copied().map(|(s, z)| (s, false, Some(z))))
            .chain(sidebar_lens.map(|s| (s, true, None))) {
            if let Some(z) = front_z {
                if !z.is_finite() || z <= scene::GLASS_FRONT_Z || z >= 2.5 {
                    return Err("foreground glass depth must lie between structural glass and camera".into());
                }
            }
            let ChatGlassSurface { surface: s, clip: [l, t, r, b] } = input;
            let (center, mut half, corner) = s.world_geometry()?;
            if mounted {
                // Allow layout roundoff, then canonicalize to an exact circle.
                let radius = half[0].min(half[1]);
                let tolerance = radius * 1.0e-4;
                if !(1.0e-6..=0.5).contains(&radius) ||
                    (half[0] - half[1]).abs() > tolerance || radius - corner > tolerance {
                    return Err("mounted sidebar lens requires a circular glass surface".into());
                }
                half = [radius; 2];
            }
            if ![l, t, r, b].iter().all(|v| v.is_finite()) || r < l || b < t {
                return Err("invalid chat glass clip".into());
            }
            let l = l.max(0.0);
            let r = r.min(s.viewport_width);
            let t = t.max(0.0);
            let b = b.min(s.viewport_height);
            // Test the original logical bounds in f64 so an exact clip touch
            // does not survive as an f32 world-space rounding sliver.
            if l >= r || t >= b || s.x >= r || s.y >= b ||
                f64::from(s.x) + f64::from(s.width) <= f64::from(l) ||
                f64::from(s.y) + f64::from(s.height) <= f64::from(t) { continue; }
            let h = f64::from(s.viewport_height);
            let w = f64::from(s.viewport_width);
            let x = |x| ((f64::from(x) - w) / h + f64::from(0.8_f32)) as f32;
            let y = |y| (0.5 - f64::from(y) / h) as f32;
            // Keep the scroller mask independent of the true face (including the
            // true AABB, to avoid assigning a rounding seam to the optical clip).
            let clip = [x(l), y(b), x(r), y(t)];
            if !clip.iter().all(|v| v.is_finite()) { return Err("chat clip exceeds world geometry limits".into()); }
            if clip[0].max(center[0] - half[0]) >= clip[2].min(center[0] + half[0]) ||
                clip[1].max(center[1] - half[1]) >= clip[3].min(center[1] + half[1]) { continue; }
            let (z, half_z, kind, profile) = if mounted {
                // A compact mounted lens has a small physical shoulder. Using
                // the parent panel's wide roll tilts several pixels away from
                // the lamp and shadows its return on the surrounding rail.
                let half_z = (half[0] * MOUNTED_HALF_Z_PER_RADIUS).min(MOUNTED_MAX_HALF_Z);
                (MOUNTED_REAR_Z + half_z, half_z, 1.0, half[0] * MOUNTED_ROLL_PER_RADIUS)
            } else if let Some(front) = front_z {
                let half_z = MOUNTED_MAX_HALF_Z.min(half[0]).min(half[1])
                    .min((front - scene::GLASS_FRONT_Z) * 0.5);
                (front - half_z, half_z, 0.0, corner)
            } else {
                let half_z = scene::GLASS_FULL_THICKNESS * 0.5;
                (scene::GLASS_FRONT_Z - half_z, half_z, 0.0, corner)
            };
            patches.push(Patch {
                center: [center[0], center[1], z, profile],
                half: [half[0], half[1], half_z, kind],
                clip,
            });
        }
        Ok(Self { patches })
    }

    pub(super) fn count(&self) -> u32 { self.patches.len() as u32 }

    // One-based location of the mounted tail; zero when absent or culled.
    pub(super) fn mounted_tail(&self) -> u32 {
        self.patches.last().filter(|p| p.half[3] == 1.0).map_or(0, |_| self.count())
    }

    #[cfg(test)]
    pub(super) fn use_legacy_mounted_profile(&mut self) {
        let p = self.patches.last_mut().filter(|p| p.half[3] == 1.0).expect("mounted test disc");
        p.center[2] = MOUNTED_REAR_Z + MOUNTED_MAX_HALF_Z;
        p.half[2] = MOUNTED_MAX_HALF_Z;
        p.center[3] = p.half[0];
    }

    pub(super) fn upload(&self, queue: &wgpu::Queue, uniform: &wgpu::Buffer) {
        if self.patches.is_empty() { return; }
        // viewport.z bounds the live prefix; the absent/retired tail is never read.
        queue.write_buffer(uniform, OFFSET, bytemuck::cast_slice(&self.patches));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass_surface::GlassSurface;

    #[test]
    fn chat_layout_clip_keeps_authored_surface_and_culls_empty_shapes() {
        let surface = GlassSurface { x: 24.0, y: -12.0, width: 48.0, height: 40.0,
            viewport_width: 100.0, viewport_height: 60.0, corner_radius: 6.0 };
        let whole = ChatGlassSurface { surface, clip: [0.0, 0.0, 100.0, 60.0] };
        let trimmed = ChatGlassSurface { clip: [0.0, 8.0, 100.0, 60.0], ..whole };
        let no_hit = ChatGlassSurface { clip: [0.0, 28.0, 100.0, 60.0], ..whole };
        let input = ChatGlass::new(&[whole, trimmed, no_hit], None).unwrap();
        assert_eq!(input.count(), 2);
        assert_eq!(input.patches[0].center, input.patches[1].center);
        assert_eq!(input.patches[0].half, input.patches[1].half);
        assert_ne!(input.patches[0].clip, input.patches[1].clip);
        assert_eq!(ChatGlass::new(&[no_hit], None).unwrap().count(), 0);
        assert_eq!(ChatGlass::new(&[whole; MAX_SURFACES], None).unwrap().count() as usize, MAX_SURFACES);
        assert!(ChatGlass::new(&[whole; MAX_SURFACES + 1], None).is_err());
        assert!(ChatGlass::new(&[ChatGlassSurface { clip: [1.0, 0.0, -1.0, 1.0], ..whole }], None).is_err());
    }

    #[test]
    fn foreground_rectangles_keep_kind_zero_finite_depth_and_original_clip() {
        let surface = ChatGlassSurface {
            surface: GlassSurface { x: 12.0, y: 8.0, width: 80.0, height: 32.0,
                viewport_width: 128.0, viewport_height: 64.0, corner_radius: 8.0 },
            clip: [0.0, 12.0, 128.0, 64.0],
        };
        let legacy = ChatGlass::new(&[surface], None).unwrap();
        let list = ChatGlass::with_depth(&[surface], &[(surface, 0.36), (surface, 0.62)], None).unwrap();
        assert_eq!(list.count(), 3);
        assert_eq!(list.mounted_tail(), 0);
        for (patch, front) in list.patches[1..].iter().zip([0.36, 0.62]) {
            assert_eq!(patch.half[3], 0.0);
            assert!(patch.half[2] > 0.0 && patch.half[2] <= 0.020);
            assert!((patch.center[2] + patch.half[2] - front).abs() < 1.0e-6);
            assert!(patch.center[2] - patch.half[2] > scene::GLASS_FRONT_Z);
            assert_eq!(patch.center[..2], legacy.patches[0].center[..2]);
            assert_eq!(patch.clip, legacy.patches[0].clip);
            assert_eq!(patch.center[3], legacy.patches[0].center[3]);
        }
        assert_eq!(ChatGlass::with_depth(&[], &[(surface, 0.36); MAX_SURFACES], None).unwrap().count(), 64);
        assert!(ChatGlass::with_depth(&[surface], &[(surface, 0.36); MAX_SURFACES], None).is_err());
        for depth in [f32::NAN, f32::INFINITY, scene::GLASS_FRONT_Z, 2.5] {
            assert!(ChatGlass::with_depth(&[], &[(surface, depth)], None).is_err());
        }
        let hidden = ChatGlassSurface { clip: [0.0, 0.0, 12.0, 64.0], ..surface };
        assert_eq!(ChatGlass::with_depth(&[], &[(hidden, 0.62)], None).unwrap().count(), 0);
    }

    #[test]
    fn foreground_shader_uses_finite_geometry_and_retained_transmission() {
        let chat = include_str!("shaders/chat_glass.wgsl");
        let optics = include_str!("shaders/lens_optics.wgsl");
        assert!(chat.contains("if (chat_foreground(u.chat_patches[id]))"));
        assert!(optics.contains("keep == 0u || chat_foreground(chat.surface)"));
        assert!(optics.contains("chat_segment_hits(pane, origin, end, start)"));
        assert!(optics.contains("disc = chat_sample_hit(point, mounted.mask)"));
    }

    #[test]
    fn mounted_disc_is_explicit_last_and_shares_the_budget() {
        let disc = ChatGlassSurface {
            surface: GlassSurface { x: 10.0, y: 10.0, width: 28.0, height: 28.0,
                viewport_width: 128.0, viewport_height: 64.0, corner_radius: 14.0 },
            clip: [0.0, 0.0, 128.0, 64.0],
        };
        let list = ChatGlass::new(&[disc; MAX_SURFACES - 1], Some(disc)).unwrap();
        assert_eq!(list.mounted_tail(), MAX_SURFACES as u32);
        assert!(list.patches[..MAX_SURFACES - 1].iter().all(|p| p.half[3] == 0.0));
        let mount = list.patches.last().unwrap();
        assert_eq!(mount.half[3], 1.0);
        assert_eq!(mount.half[0], mount.half[1]);
        assert!((mount.center[3] * 64.0 - 14.0 / 24.0).abs() < 1.0e-6);
        let tall = ChatGlassSurface {
            surface: GlassSurface { width: 36.0, height: 36.0, corner_radius: 18.0, viewport_height: 1382.0, ..disc.surface }, ..disc
        };
        let tall = ChatGlass::new(&[], Some(tall)).unwrap();
        let lens = &tall.patches[0];
        assert!((lens.center[3] * 1382.0 - 0.75).abs() < 1.0e-6);
        assert!((2.0 * lens.half[2] * 1382.0 - 9.0).abs() < 1.0e-5);
        assert!(mount.center[2] - mount.half[2] > scene::GLASS_FRONT_Z);
        assert!(mount.center[2] + mount.half[2] < 0.495);
        assert!(ChatGlass::new(&[disc; MAX_SURFACES], Some(disc)).is_err());
        let rectangle = ChatGlassSurface { surface: GlassSurface { width: 30.0, ..disc.surface }, ..disc };
        assert!(ChatGlass::new(&[], Some(rectangle)).is_err());
        let hidden = ChatGlassSurface { clip: [0.0, 0.0, 10.0, 64.0], ..disc };
        assert_eq!(ChatGlass::new(&[disc], Some(hidden)).unwrap().mounted_tail(), 0);
    }
}
