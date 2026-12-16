//! Bounded descriptor suffix of the shared frame uniform; see chat_hit.wgsl.
use crate::{glass_surface::{ChatGlassSurface, GlassPose, session_card_cut}, gpu_types::GpuUniforms, scene};
use bytemuck::{Pod, Zeroable};

pub(super) const MAX_SURFACES: usize = 256;
const OFFSET: u64 = std::mem::size_of::<GpuUniforms>() as u64;
const MOUNTED_MAX_HALF_Z: f32 = 0.020;
const COMPACT_THICKNESS_RATIO: f32 = 0.25;
const MOUNTED_ROLL_PER_RADIUS: f32 = 1.0 / 24.0;
const MOUNTED_REAR_Z: f32 = scene::GLASS_FRONT_Z + 0.005;
const ROUNDED: f32 = 0.0;
const MOUNTED: f32 = 1.0;
const SESSION_CARD: f32 = 2.0;
const FOREGROUND: f32 = 3.0;
const TRANSCRIPT_RAISED: f32 = 4.0;
const BODY_RAISED: f32 = 5.0;
const BODY_TRANSCRIPT_RAISED: f32 = 6.0;
const DIVIDER: f32 = 7.0;
const STAR: f32 = 8.0;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
struct Patch {
    center: [f32; 4], // world x/y/z; corner radius, roll cap or chamfer
    half: [f32; 4],   // world XYZ half extents and kind
    clip: [f32; 4],   // world low x/y, high x/y; independent of the authored shape
}

#[derive(Default, PartialEq)]
pub(super) struct ChatGlass {
    patches: Vec<Patch>,
    poses: Vec<u32>,
    /// The request panel reads the same transcript as the Composer, below any menu.
    pub(super) request_depth: Option<f32>,
}

impl ChatGlass {
    const POSE_OFFSET: u64 = OFFSET + (MAX_SURFACES * std::mem::size_of::<Patch>()) as u64;
    pub(super) const UNIFORM_SIZE: u64 = Self::POSE_OFFSET + (MAX_SURFACES * 4) as u64;

    /// Semantic seats keep transcript glass behind the Composer, even when
    /// their authored front depths coincide with Composer-local cards.
    pub(super) fn optical_layers(&self) -> Vec<(u32, f32, [f32; 4])> {
        self.layers().collect()
    }

    /// The unread strip and its expanded panel share one foreground seat.
    /// Match the surviving material, independent of tilt and Popup tail order.
    pub(super) fn sidebar_layers(&self) -> impl Iterator<Item = (f32, [f32; 4])> + '_ {
        let material = GlassPose::default().sidebar_overlay().0 >> 24;
        self.layers().zip(&self.poses).filter_map(move |((rank, depth, bounds), &pose)|
            (rank == 5 && pose >> 24 == material).then_some((depth, bounds)))
    }

    fn layers(&self) -> impl Iterator<Item = (u32, f32, [f32; 4])> + '_ {
        self.patches.iter().map(|p| {
            let rank = match p.half[3] {
                TRANSCRIPT_RAISED | BODY_TRANSCRIPT_RAISED => 2,
                BODY_RAISED => 2,
                MOUNTED | STAR => 4,
                FOREGROUND if p.center[2] + p.half[2] > 0.495 => 5,
                FOREGROUND => 4,
                _ => 1,
            };
            (rank, p.center[2] + p.half[2], [
                (p.center[0] - p.half[0]).max(p.clip[0]),
                (p.center[1] - p.half[1]).max(p.clip[1]),
                (p.center[0] + p.half[0]).min(p.clip[2]),
                (p.center[1] + p.half[1]).min(p.clip[3]),
            ])
        })
    }

    pub(super) fn new(surfaces: &[ChatGlassSurface], sidebar_lens: Option<ChatGlassSurface>) -> Result<Self, String> {
        Self::with_depth(surfaces, &[], sidebar_lens)
    }

    pub(super) fn with_depth(surfaces: &[ChatGlassSurface], foreground: &[(ChatGlassSurface, f32)],
        sidebar_lens: Option<ChatGlassSurface>) -> Result<Self, String> {
        Self::with_cards(surfaces, foreground, &[], sidebar_lens)
    }

    pub(super) fn with_cards(surfaces: &[ChatGlassSurface], foreground: &[(ChatGlassSurface, f32)],
        session_cards: &[ChatGlassSurface], sidebar_lens: Option<ChatGlassSurface>) -> Result<Self, String> {
        Self::with_scopes(surfaces, foreground, session_cards, &[], sidebar_lens)
    }

    pub(super) fn with_scopes(surfaces: &[ChatGlassSurface], foreground: &[(ChatGlassSurface, f32)],
        session_cards: &[ChatGlassSurface], transcript: &[(ChatGlassSurface, f32)],
        sidebar_lens: Option<ChatGlassSurface>) -> Result<Self, String> {
        let raised = transcript.iter().map(|&(s, z)| (s, TRANSCRIPT_RAISED, Some(z)))
            .chain(foreground.iter().map(|&(s, z)| (s, FOREGROUND, Some(z))));
        Self::pack(surfaces, session_cards, transcript.len().saturating_add(foreground.len()), raised, sidebar_lens, &[])
    }

    pub(super) fn with_body_scopes(surfaces: &[ChatGlassSurface], dividers: &[ChatGlassSurface], foreground: &[(ChatGlassSurface, f32, bool)],
        session_cards: &[ChatGlassSurface], transcript: &[(ChatGlassSurface, f32, bool)], poses: &[(ChatGlassSurface, GlassPose)],
    ) -> Result<Self, String> {
        let raised = transcript.iter().map(|&(s, z, body)|
            (s, if body { BODY_TRANSCRIPT_RAISED } else { TRANSCRIPT_RAISED }, Some(z)))
            .chain(foreground.iter().map(|&(s, z, body)| (s, if body { BODY_RAISED } else { FOREGROUND }, Some(z))));
        let extra = dividers.iter().map(|&s| (s, DIVIDER, None)).chain(raised);
        Self::pack(surfaces, session_cards, dividers.len() + transcript.len() + foreground.len(), extra, None, poses)
    }

    fn pack(surfaces: &[ChatGlassSurface], session_cards: &[ChatGlassSurface], extra_len: usize,
        extra: impl Iterator<Item = (ChatGlassSurface, f32, Option<f32>)>, sidebar_lens: Option<ChatGlassSurface>,
        poses: &[(ChatGlassSurface, GlassPose)],
    ) -> Result<Self, String> {
        let count = [surfaces.len(), session_cards.len(), extra_len, sidebar_lens.is_some() as usize]
            .into_iter().fold(0usize, usize::saturating_add);
        if count > MAX_SURFACES {
            return Err(format!("chat glass accepts at most {MAX_SURFACES} measured surfaces"));
        }
        let mut patches = Vec::new();
        let mut packed = Vec::new();
        let mut request_depth = None;
        // Cards sit behind ordinary surfaces (including bubbles) and menus.
        for (input, kind, front_z) in session_cards.iter().copied().map(|s| (s, SESSION_CARD, None))
            .chain(surfaces.iter().copied().map(|s| (s, ROUNDED, None)))
            .chain(extra)
            .chain(sidebar_lens.map(|s| (s, MOUNTED, None))) {
            if let Some(z) = front_z {
                if !z.is_finite() || z <= scene::GLASS_FRONT_Z || z >= 2.5 {
                    return Err("foreground glass depth must lie between structural glass and camera".into());
                }
            }
            let ChatGlassSurface { surface: s, clip: [l, t, r, b] } = input;
            let (center, mut half, corner) = s.world_geometry()?;
            if kind == MOUNTED {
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
            let card_cut = if kind == SESSION_CARD {
                let cut = f64::from(session_card_cut(s.width, s.height));
                // Each corner triangle is outside when even the farthest
                // clip point from that corner has inward x + y <= cut.
                let left = f64::from(s.x);
                let top = f64::from(s.y);
                let right = left + f64::from(s.width);
                let bottom = top + f64::from(s.height);
                let x = (f64::from(r) - left).min(right - f64::from(l));
                let y = (f64::from(b) - top).min(bottom - f64::from(t));
                if x + y <= cut { continue; }
                (cut / h) as f32
            } else { 0.0 };
            let w = f64::from(s.viewport_width);
            let x = |x| ((f64::from(x) - w) / h + f64::from(0.8_f32)) as f32;
            let y = |y| (0.5 - f64::from(y) / h) as f32;
            // Keep the scroller mask independent of the true face (including the
            // true AABB, to avoid assigning a rounding seam to the optical clip).
            let clip = [x(l), y(b), x(r), y(t)];
            if !clip.iter().all(|v| v.is_finite()) { return Err("chat clip exceeds world geometry limits".into()); }
            if clip[0].max(center[0] - half[0]) >= clip[2].min(center[0] + half[0]) ||
                clip[1].max(center[1] - half[1]) >= clip[3].min(center[1] + half[1]) { continue; }
            let pose = if front_z.is_some() || kind == SESSION_CARD {
                poses.iter().find(|(face, _)| *face == input).map(|(_, pose)| *pose).unwrap_or_default()
            } else { GlassPose::default() };
            let (z, half_z, profile) = if kind == MOUNTED {
                // A compact mounted lens has a small physical shoulder. Using
                // the parent panel's wide roll tilts several pixels away from
                // the lamp and shadows its return on the surrounding rail.
                let half_z = (half[0] * COMPACT_THICKNESS_RATIO).min(MOUNTED_MAX_HALF_Z);
                (MOUNTED_REAR_Z + half_z, half_z, half[0] * MOUNTED_ROLL_PER_RADIUS)
            } else if let Some(front) = front_z {
                // Keep the picker seats fixed; only the optical path grows into the plate.
                let cap = if pose.0 >> 24 == GlassPose::default().picker().0 >> 24 {
                    2.0 * MOUNTED_MAX_HALF_Z
                } else { MOUNTED_MAX_HALF_Z };
                let half_z = cap.min(half[0]).min(half[1]).min((front - scene::GLASS_FRONT_Z) * 0.5);
                // CPU and shader group by the exact bits of center.z + half.z.
                // At a rounding tie, trim thickness by one ULP so tilting a
                // narrow strip cannot split it off its panel's replay layer.
                let half_z = if (front - half_z) + half_z == front { half_z } else { half_z.next_down() };
                (front - half_z, half_z, corner)
            } else {
                // Keep the front seat and thickness while chat_shape stretches
                // the bevel laterally, leaving at least half the strip flat.
                let half_z = if kind == DIVIDER {
                    half[0].min(half[1]) * COMPACT_THICKNESS_RATIO
                } else { scene::GLASS_FULL_THICKNESS * 0.5 };
                let profile = if kind == SESSION_CARD { card_cut } else { corner };
                (scene::GLASS_FRONT_Z - half_z, half_z, profile)
            };
            // Index after clip culling, in the same order as the optical owners.
            // One coplanar inlay replaces the plate only at its covered taps.
            let (kind, packed_pose) = if pose == GlassPose::STAR { (STAR, 0) } else { (kind, pose.0) };
            if kind == FOREGROUND && packed_pose >> 24 == GlassPose::default().request_panel().0 >> 24 {
                request_depth = Some(z + half_z);
            }
            packed.push(packed_pose);
            patches.push(Patch {
                center: [center[0], center[1], z, profile],
                half: [half[0], half[1], half_z, kind],
                clip,
            });
        }
        Ok(Self { patches, poses: packed, request_depth })
    }

    pub(super) fn count(&self) -> u32 { self.patches.len() as u32 }

    // The surviving raised slabs and mounted lens form a paint-ordered suffix.
    pub(super) fn foreground_start(&self) -> u32 {
        self.patches.partition_point(|p| matches!(p.half[3], ROUNDED | SESSION_CARD | DIVIDER)) as u32
    }

    pub(super) fn popup_forces_frost(&self) -> bool {
        self.poses.last().is_some_and(|pose| pose >> 24 != 0)
    }

    pub(super) fn has_popup_replay_tail(&self) -> bool {
        self.patches.last().is_some_and(|p| p.half[3] == FOREGROUND)
    }

    // One-based location of the mounted tail; zero when absent or culled.
    #[cfg(test)]
    fn mounted_tail(&self) -> u32 {
        self.patches.last().filter(|p| p.half[3] == MOUNTED).map_or(0, |_| self.count())
    }

    pub(super) fn upload(&self, queue: &wgpu::Queue, uniform: &wgpu::Buffer) {
        if self.patches.is_empty() { return; }
        // viewport.z bounds the live prefix; the absent/retired tail is never read.
        queue.write_buffer(uniform, OFFSET, bytemuck::cast_slice(&self.patches));
        queue.write_buffer(uniform, Self::POSE_OFFSET, bytemuck::cast_slice(&self.poses));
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
    fn divider_uses_compact_section_on_the_shared_base_plane() {
        let surface = GlassSurface { x: 10., y: 4., width: 16., height: 52., viewport_width: 100., viewport_height: 60., corner_radius: 1.5 };
        let strip = ChatGlassSurface { surface, clip: [0., 0., 100., 60.] };
        let list = ChatGlass::with_body_scopes(&[strip], &[strip], &[(strip, 0.62, false)], &[], &[], &[]).unwrap();
        assert_eq!(list.foreground_start(), 2);
        assert_eq!(list.patches[1].half[3], DIVIDER);
        assert_eq!(list.optical_layers()[0], list.optical_layers()[1]);
        let [base, divider] = [list.patches[0], list.patches[1]];
        assert_eq!(base.half[2], scene::GLASS_FULL_THICKNESS * 0.5);
        assert_eq!(base.center[..2], divider.center[..2]);
        assert_eq!(base.center[3], divider.center[3]);
        assert!((2. * divider.half[2] * surface.viewport_height - 4.).abs() < 1.0e-5);
        let horizontal = ChatGlassSurface { surface: GlassSurface { width: 52., height: 14., ..surface }, ..strip };
        let list = ChatGlass::with_body_scopes(&[], &[horizontal], &[], &[], &[], &[]).unwrap();
        let divider = list.patches[0];
        assert_eq!(divider.center[2] + divider.half[2], scene::GLASS_FRONT_Z);
        assert!((2. * divider.half[2] * surface.viewport_height - 3.5).abs() < 1.0e-5);
    }

    #[test]
    fn session_card_patch_is_capped_clipped_and_sorted_in_the_shared_budget() {
        let surface = GlassSurface { x: 12.0, y: 8.0, width: 80.0, height: 32.0,
            viewport_width: 128.0, viewport_height: 64.0, corner_radius: 8.0 };
        let wide = ChatGlassSurface { surface, clip: [0.0, 0.0, 128.0, 64.0] };
        let narrow = ChatGlassSurface { surface: GlassSurface { width: 16.0, ..surface },
            clip: [0.0, 13.5, 128.0, 64.0] };
        let pose = GlassPose::new([0.7, -0.4], 1., false);
        let tilted = ChatGlass::with_body_scopes(&[wide], &[], &[], &[wide, narrow], &[], &[(wide, pose)]).unwrap();
        assert_eq!(tilted.poses, [pose.0, 0, 0]);
        let foreground = [(wide, 0.62)];
        let layout = ChatGlass::with_cards(&[wide], &foreground, &[wide, narrow], None).unwrap();
        assert_eq!(std::mem::size_of::<Patch>(), 48);
        assert_eq!(layout.count(), 4);
        assert_eq!(layout.foreground_start(), 3);
        assert_eq!(layout.mounted_tail(), 0);
        let [card, capped, bubble, menu] = layout.patches.as_slice() else { unreachable!() };
        assert_eq!([card.half[3], capped.half[3], bubble.half[3], menu.half[3]],
            [SESSION_CARD, SESSION_CARD, ROUNDED, FOREGROUND]);
        assert!((card.center[3] * surface.viewport_height - 6.4).abs() < 1e-5);
        assert!((capped.center[3] * surface.viewport_height - 3.2).abs() < 1e-5);
        assert_eq!(bubble.center[3], surface.corner_radius / surface.viewport_height);
        assert_eq!(card.center[..3], bubble.center[..3]);
        assert_eq!(card.half[..3], bubble.half[..3]);
        assert_eq!(card.clip, bubble.clip);
        assert_eq!(capped.clip[3], 0.5 - 13.5 / 64.0);
        assert!(menu.center[2] - menu.half[2] > scene::GLASS_FRONT_Z);
        let hidden = ChatGlassSurface { clip: [0.0, 40.0, 128.0, 64.0], ..wide };
        assert_eq!(ChatGlass::with_cards(&[], &[], &[hidden], None).unwrap().count(), 0);
        let clipped = ChatGlassSurface { clip: [16.0, 18.25, 88.0, 29.0], ..wide };
        let layout = ChatGlass::with_cards(&[], &[], &[wide, clipped], None).unwrap();
        assert_eq!(layout.count(), 2);
        assert_eq!(layout.patches[0].center, layout.patches[1].center);
        assert_eq!(layout.patches[0].half, layout.patches[1].half);
        assert_ne!(layout.patches[0].clip, layout.patches[1].clip);
        assert_eq!(ChatGlass::with_cards(&[wide], &foreground, &[wide; 62], None).unwrap().count(), 64);
        assert_eq!(ChatGlass::with_cards(&[wide], &foreground, &[wide; 63], None).unwrap().count(), 65);
        assert_eq!(ChatGlass::with_cards(&[wide], &foreground, &[wide; MAX_SURFACES - 2], None).unwrap().count(), MAX_SURFACES as u32);
        assert_eq!(ChatGlass::with_cards(&[wide], &foreground, &[wide; MAX_SURFACES - 1], None).err().unwrap(),
            "chat glass accepts at most 256 measured surfaces");
    }

    #[test]
    fn dense_rail_cards_and_content_keep_the_full_foreground_suffix() {
        let surface = ChatGlassSurface {
            surface: GlassSurface { x: 12.0, y: 8.0, width: 80.0, height: 32.0,
                viewport_width: 128.0, viewport_height: 64.0, corner_radius: 8.0 },
            clip: [0.0, 0.0, 128.0, 64.0],
        };
        let content = [(surface, 0.36); MAX_SURFACES - 60];
        let list = ChatGlass::with_cards(&[surface; 40], &content, &[surface; 20], None).unwrap();
        assert_eq!(list.count(), 256);
        assert_eq!(list.foreground_start(), 60);
        for index in [63, 64, 127, 128, 191, 192, 255] {
            assert_eq!(list.patches[index].half[3], FOREGROUND);
        }
        assert_eq!(std::mem::size_of::<Patch>(), 48);
        assert!(ChatGlass::UNIFORM_SIZE <= 16 * 1024);
        let shader = include_str!("shaders/chat_geometry.wgsl");
        assert!(shader.contains("const CHAT_CAPACITY: u32 = 256u;"));
        assert!(shader.contains("alias ChatMask = array<u32, 8>;"));
    }

    #[test]
    fn session_card_culls_all_four_corner_only_clips_but_keeps_slivers() {
        let surface = GlassSurface { x: 12.0, y: 8.0, width: 80.0, height: 40.0,
            viewport_width: 128.0, viewport_height: 64.0, corner_radius: 0.0 };
        // The cut is 8 logical pixels. A clip that touches its diagonal at
        // exactly one point has zero area; slightly more must still upload.
        for (left, right) in [(12.0, 16.0), (88.0, 92.0)] {
            for (top, bottom, direction) in [(8.0, 12.0, 1.0), (44.0, 48.0, -1.0)] {
                for (inset, count) in [(-0.25, 0), (0.0, 0), (0.25, 1)] {
                    let clip = if direction > 0.0 {
                        [left, top, right, bottom + inset]
                    } else {
                        [left, top - inset, right, bottom]
                    };
                    let card = ChatGlassSurface { surface, clip };
                    assert_eq!(ChatGlass::with_cards(&[], &[], &[card], None).unwrap().count(), count, "{clip:?}");
                }
            }
        }
    }

    #[test]
    fn tilting_unread_strip_and_panel_keep_one_exact_replay_depth() {
        let face = |height, y| ChatGlassSurface {
            surface: GlassSurface { x: 20., y, width: 360., height, viewport_width: 1920.,
                viewport_height: 1080., corner_radius: 16. },
            clip: [0., 0., 400., 1080.],
        };
        let panel = face(266., 700.);
        for step in 0..=1000 {
            let y = step as f32 * 0.001;
            let strip = face(40. + (0.48 - 40. * (1. - (0.19 * y).cos())), 980.);
            let pose = GlassPose::new([0., y], 1., false).sidebar_overlay();
            let glass = ChatGlass::with_body_scopes(&[], &[], &[(strip, 0.54, false), (panel, 0.54, false)],
                &[], &[], &[(strip, pose), (panel, pose)]).unwrap();
            assert!(glass.sidebar_layers().map(|(z, _)| z).eq([0.54, 0.54]), "tilt {y}");
        }
    }

    #[test]
    fn foreground_rectangles_keep_explicit_kind_finite_depth_and_original_clip() {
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
            assert_eq!(patch.half[3], FOREGROUND);
            assert!(patch.half[2] > 0.0 && patch.half[2] <= 0.020);
            assert!((patch.center[2] + patch.half[2] - front).abs() < 1.0e-6);
            assert!(patch.center[2] - patch.half[2] > scene::GLASS_FRONT_Z);
            assert_eq!(patch.center[..2], legacy.patches[0].center[..2]);
            assert_eq!(patch.clip, legacy.patches[0].clip);
            assert_eq!(patch.center[3], legacy.patches[0].center[3]);
        }
        let picker = ChatGlass::with_body_scopes(&[], &[], &[(surface, 0.62, false)], &[], &[],
            &[(surface, GlassPose::default().picker())]).unwrap();
        let plate = &picker.patches[0];
        assert_eq!(plate.half[2], 2. * list.patches[2].half[2]);
        assert_eq!(plate.center[2] + plate.half[2], 0.62);
        assert_eq!(plate.clip, list.patches[2].clip);
        assert!(picker.popup_forces_frost());
        assert_eq!(ChatGlass::with_depth(&[], &[(surface, 0.36); MAX_SURFACES], None).unwrap().count(), MAX_SURFACES as u32);
        assert!(ChatGlass::with_depth(&[surface], &[(surface, 0.36); MAX_SURFACES], None).is_err());
        for depth in [f32::NAN, f32::INFINITY, scene::GLASS_FRONT_Z, 2.5] {
            assert!(ChatGlass::with_depth(&[], &[(surface, depth)], None).is_err());
        }
        // At one ULP above the panel the packed center may round back to
        // the structural front. The descriptor still has explicit priority.
        let near = f32::from_bits(scene::GLASS_FRONT_Z.to_bits() + 1);
        let close = ChatGlass::with_depth(&[], &[(surface, near)], None).unwrap();
        assert_eq!(close.patches[0].half[3], FOREGROUND);
        let hidden = ChatGlassSurface { clip: [0.0, 0.0, 12.0, 64.0], ..surface };
        assert_eq!(ChatGlass::with_depth(&[], &[(hidden, 0.62)], None).unwrap().count(), 0);
    }

    #[test]
    fn transcript_kind_keeps_finite_glass_and_live_popup_tail() {
        let slab = ChatGlassSurface {
            surface: GlassSurface { x: 20.0, y: 12.0, width: 60.0, height: 28.0,
                viewport_width: 96.0, viewport_height: 68.0, corner_radius: 5.0 },
            clip: [0.0, 14.125, 96.0, 68.0],
        };
        let hidden = ChatGlassSurface { clip: [0.0, 0.0, 19.0, 68.0], ..slab };
        let raised = (slab, 0.36);
        let popup = (slab, 0.62);
        let scoped = ChatGlass::with_scopes(&[slab], &[raised, popup], &[slab], &[(hidden, 0.36), raised], None).unwrap();
        assert_eq!(scoped.foreground_start(), 2);
        assert_eq!(scoped.count() - scoped.foreground_start(), 3);
        assert_eq!(scoped.patches.iter().map(|p| p.half[3]).collect::<Vec<_>>(),
            [SESSION_CARD, ROUNDED, TRANSCRIPT_RAISED, FOREGROUND, FOREGROUND]);
        assert_eq!(scoped.patches[2].center, scoped.patches[3].center);
        assert_eq!(scoped.patches[2].half[..3], scoped.patches[3].half[..3]);
        assert_eq!(scoped.patches[2].clip, scoped.patches[3].clip);
        assert!(scoped.has_popup_replay_tail());
        assert!(!ChatGlass::with_scopes(&[], &[(hidden, 0.62)], &[], &[raised], None).unwrap().has_popup_replay_tail());
        assert!(ChatGlass::with_scopes(&[slab], &[popup], &[slab; 61], &[raised], None).is_ok());
        assert!(ChatGlass::with_scopes(&[slab], &[popup], &[slab; MAX_SURFACES - 3], &[raised], None).is_ok());
        assert!(ChatGlass::with_scopes(&[slab], &[popup], &[slab; MAX_SURFACES - 2], &[raised], None).is_err());
        assert!(ChatGlass::with_scopes(&[], &[], &[], &[(slab, f32::NAN)], None).is_err());
    }

    #[test]
    fn foreground_shader_uses_finite_geometry_and_retained_transmission() {
        let hit = include_str!("shaders/chat_hit.wgsl");
        let screen = include_str!("shaders/lens_screen.wgsl");
        assert!(hit.contains("let start = chat_foreground_start();"));
        assert!(screen.contains("chat_sample_hit(xy, mounted_mask)"));
        assert!(screen.contains("chat_in_front(mounted, hit.z)"));
        assert!(screen.contains("hit.surface.half.w == CHAT_FOREGROUND"));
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
        assert_eq!(list.foreground_start(), (MAX_SURFACES - 1) as u32);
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
