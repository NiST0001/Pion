//! Layout-owned UI material inputs, in logical coordinates.
use crate::glass_surface::GlassSurface;

/// Authored linear source colors shared by the native layout-owned lamps.
pub const UI_BLUE: [f32; 3] = [0.30, 0.80, 1.0];
pub const UI_GOLD: [f32; 3] = [1.0, 0.34, 0.052];
/// Rounded sRGB encodings for GPUI foreground ink, not optical inputs.
pub const UI_BLUE_SRGB: u32 = 0x95e7ff;
pub const UI_ORANGE_SRGB: u32 = 0xff681f;
pub const UI_GOLD_SRGB: u32 = 0xff9e40;

const UI_LIGHT_GPU_LIMIT: f32 = 1.0e20;
const UI_EMITTER_PLANE_Z: f32 = 0.495;
// Shared with lens_mount.wgsl for corner brackets and the Oneiron topbar underline.
const UI_LIGHT_MAX_STANDOFF_PX: f32 = 120.0;

/// Shared finite-source bracket plane, halfway toward the UI plane with a logical-pixel rise cap.
pub fn corner_light_plane(front: f32, viewport_height: f32) -> f32 {
    let rise = (UI_LIGHT_MAX_STANDOFF_PX / viewport_height)
        .min(0.5 * (UI_EMITTER_PLANE_Z - front).max(0.));
    UI_EMITTER_PLANE_Z.min(front + rise)
}

/// A layout-owned coloured emitter, in logical pixels and linear RGB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UiLightShape {
    Disc { radius: f32 },
    /// Topbar source: emit only toward world +Y, bounded by the source's bottom edge.
    UpwardSegment { end: [f32; 2], stroke: f32, end_ratio: f32, clip: Option<[f32; 4]> },
    UpwardRoundedTrapezoid { top_width: f32, bottom_width: f32, height: f32, radius: f32 },
    Ring { radius: f32, stroke: f32 },
    Segment { end: [f32; 2], stroke: f32 },
    /// Uniform capsule on an explicit positive world-Z emitting plane.
    MountedSegment { end: [f32; 2], stroke: f32, plane_z: f32, clip: Option<[f32; 4]> },
    /// Uniform capsule on a bracket above the 3000 chamfer. Clip only its emitting area.
    ComposerCorner { end: [f32; 2], stroke: f32, clip: Option<[f32; 4]> },
    /// Same capsule geometry, with radiance fading to zero at the end cap.
    FadedSegment { end: [f32; 2], stroke: f32 },
    /// Capsule oriented from peak power to `end_ratio * power`.
    GradedSegment { end: [f32; 2], stroke: f32, end_ratio: f32 },
    /// Horizontal, centered on `UiLight::center`; top is at smaller logical Y.
    /// Widths and height are full extents, with `0 < top_width < bottom_width`.
    Trapezoid { top_width: f32, bottom_width: f32, height: f32 },
    /// Same supporting edges as `Trapezoid`, with tangent circular fillets.
    /// The requested logical radius is limited to fit the supporting edges.
    RoundedTrapezoid { top_width: f32, bottom_width: f32, height: f32, radius: f32 },
    /// Rail sources intersected with the logical scroller mask [left, top, right, bottom].
    ClippedDisc { radius: f32, clip: [f32; 4] },
    ClippedRing { radius: f32, stroke: f32, clip: [f32; 4] },
    ClippedSegment { end: [f32; 2], stroke: f32, faded: bool, clip: [f32; 4] },
    ClippedGradedSegment { end: [f32; 2], stroke: f32, end_ratio: f32, clip: [f32; 4] },
    /// One X-monotone face; sides are logical [x, top_y, bottom_y].
    FilmBand { left: [f32; 3], right: [f32; 3] },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UiLight {
    pub id: u64,
    pub center: [f32; 2],
    pub viewport: [f32; 2],
    pub color: [f32; 3],
    pub power: f32,
    pub shape: UiLightShape,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GpuUiLight {
    /// World XY of the center/start, then end XY. Film stores its two
    /// bottom vertices here and the top Ys in shape.yz. For trapezoids the last
    /// two lanes are bottom half-width and either stand-off (sharp) or fillet
    /// radius (rounded; positive for the topbar mount, negative otherwise).
    position: [f32; 4],
    /// Integer kind plus 0.25 upward emission or 0.5 explicit segment-plane tag;
    /// radius/segment profile/trapezoid top half-width, stroke/trapezoid half-height,
    /// and reciprocal logical viewport height. Negative capsule profile is uniform:
    /// Kind 2 caps composer stand-off; 2.5 and 2.75 store the negated actual world Z.
    shape: [f32; 4],
    /// Linear RGB and power.
    color: [f32; 4],
    /// World XY minimum and maximum of the visible source, used for culling and clipping.
    params: [f32; 4],
}

/// Append sixteen attenuation scalars per 64-byte block after the real lights.
pub(crate) fn light_storage_blocks(count: usize) -> Option<usize> {
    count.checked_add(count / 16 + usize::from(count % 16 != 0))
}

pub(crate) fn append_light_attenuations(lights: &mut Vec<GpuUiLight>, attenuations: &[f32]) {
    for chunk in attenuations.chunks(16) {
        let mut lanes = [0.0; 16];
        lanes[..chunk.len()].copy_from_slice(chunk);
        lights.push(GpuUiLight {
            position: lanes[0..4].try_into().unwrap(),
            shape: lanes[4..8].try_into().unwrap(),
            color: lanes[8..12].try_into().unwrap(),
            params: lanes[12..16].try_into().unwrap(),
        });
    }
}

/// Shared direct/flat-reflection bounds of the effective GPU light table.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct UiLightSpans {
    pub(crate) width: u32,
    pub(crate) max_pixel: f32,
    pub(crate) bounds: [[f32; 4]; 4],
}

impl UiLightSpans {
    // An inverted box denotes an empty span, even for very large apertures.
    const EMPTY: [f32; 4] = [f32::MAX, f32::MAX, -f32::MAX, -f32::MAX];

    pub(crate) fn from_gpu(lights: &[GpuUiLight]) -> Self {
        if lights.len() <= 8 {
            // Resolve scans small tables directly.
            return Self::default();
        }
        if u32::try_from(lights.len()).is_err() {
            return Self::default();
        }
        let mut max_pixel = 0.0_f32;
        let mut bounds = [Self::EMPTY; 4];
        let width = lights.len().div_ceil(bounds.len());
        for (span, lights) in bounds.iter_mut().zip(lights.chunks(width)) {
            for light in lights {
                let [r, g, b, power] = light.color;
                // Match lens_light_enabled. Disabled slots still occupy their original indices.
                if !(power > 0.0 && (r > 0.0 || g > 0.0 || b > 0.0)) { continue; }
                max_pixel = max_pixel.max(light.shape[3]);
                let [lx, ly, hx, hy] = light.params;
                if !light.params.into_iter().all(|v| v.abs() < UI_LIGHT_GPU_LIMIT) || lx > hx || ly > hy {
                    return Self::default();
                }
                *span = [span[0].min(lx), span[1].min(ly), span[2].max(hx), span[3].max(hy)];
            }
        }
        Self { width: width as u32, max_pixel, bounds }
    }


}

impl UiLight {
    const TOPBAR_TAB_ID: u64 = 9000;
    const TOPBAR_TAB_HEIGHT: f32 = 5.5;
    const TOPBAR_TAB_CORNER_RADIUS: f32 = 0.8;
    // Nominal bracket reach on the flat face. The optical mount site limits
    // the height at the lower roll to keep the mirror and source overlapping.
    const TOPBAR_TAB_STANDOFF: f32 = 64.0;

    /// ID 9000 in logical pixels. `y_bounds` are the visible top and measured
    /// bottom of the bar, intersected with the slot and viewport by the caller.
    /// `available_width` is the symmetric full width around `x`.
    pub fn topbar_tab(x: f32, y_bounds: [f32; 2], viewport: [f32; 2], available_width: f32) -> Option<Self> {
        let [top, lower] = y_bounds;
        let available_height = lower - top;
        if !(x.is_finite() && available_width.is_finite() && available_width > 0.0 &&
            available_height.is_finite() && available_height > 0.0) { return None; }
        let bottom_width = available_width.min(80.0);
        let height = available_height.min(Self::TOPBAR_TAB_HEIGHT).min(bottom_width * 0.25);
        if !(height > 0.0 && lower - height < lower) { return None; }
        Some(Self {
            id: Self::TOPBAR_TAB_ID, center: [x, lower - height * 0.5], viewport, color: UI_BLUE, power: 7.48,
            shape: UiLightShape::RoundedTrapezoid { top_width: 0.60 * bottom_width, bottom_width, height,
                radius: Self::TOPBAR_TAB_CORNER_RADIUS },
        })
    }

    /// Mount on the full bubble before applying its scroll and overlay clips.
    pub fn message_strip(face: GlassSurface, slot: usize, user: bool) -> Self {
        use crate::appearance::{ASSISTANT_STRIP, USER_STRIP, message_strip_id};
        let inset = 9_f32.min(face.width * 0.25);
        let (role, x) = if user { (USER_STRIP, face.x + face.width - inset) }
            else { (ASSISTANT_STRIP, face.x + inset) };
        let pad = face.corner_radius.min(face.height / 3.);
        Self {
            id: message_strip_id(role, slot),
            center: [x, face.y + pad], viewport: [face.viewport_width, face.viewport_height],
            color: [1.; 3], power: 0.4, // Full RGB comes from the role preset and its edits.
            shape: UiLightShape::MountedSegment {
                end: [x, face.y + face.height - pad], stroke: 2.5_f32.min(inset).min(pad), clip: None,
                plane_z: corner_light_plane(crate::scene::GLASS_FRONT_Z, face.viewport_height),
            },
        }
    }

    /// Explicit topbar emission tag, independent of light IDs and preferences.
    pub fn upward(mut self) -> Self {
        self.shape = match self.shape {
            UiLightShape::Segment { end, stroke } => UiLightShape::UpwardSegment { end, stroke, end_ratio: 1.0, clip: None },
            UiLightShape::GradedSegment { end, stroke, end_ratio } => UiLightShape::UpwardSegment { end, stroke, end_ratio, clip: None },
            UiLightShape::ClippedSegment { end, stroke, faded: false, clip } => UiLightShape::UpwardSegment { end, stroke, end_ratio: 1.0, clip: Some(clip) },
            UiLightShape::ClippedGradedSegment { end, stroke, end_ratio, clip } => UiLightShape::UpwardSegment { end, stroke, end_ratio, clip: Some(clip) },
            UiLightShape::RoundedTrapezoid { top_width, bottom_width, height, radius } => UiLightShape::UpwardRoundedTrapezoid { top_width, bottom_width, height, radius },
            shape => shape,
        };
        self
    }

    fn unrestricted_upward(self) -> Option<Self> {
        let shape = match self.shape {
            UiLightShape::UpwardSegment { end, stroke, end_ratio, clip } => match (end_ratio == 1.0, clip) {
                (true, None) => UiLightShape::Segment { end, stroke },
                (true, Some(clip)) => UiLightShape::ClippedSegment { end, stroke, faded: false, clip },
                (false, None) => UiLightShape::GradedSegment { end, stroke, end_ratio },
                (false, Some(clip)) => UiLightShape::ClippedGradedSegment { end, stroke, end_ratio, clip },
            },
            UiLightShape::UpwardRoundedTrapezoid { top_width, bottom_width, height, radius } => UiLightShape::RoundedTrapezoid { top_width, bottom_width, height, radius },
            _ => return None,
        };
        Some(Self { shape, ..self })
    }

    /// Actual tangent fillet radius in logical pixels; zero for other shapes.
    pub fn trapezoid_corner_radius(self) -> f32 {
        if let Some(light) = self.unrestricted_upward() { return light.trapezoid_corner_radius(); }
        let UiLightShape::RoundedTrapezoid { top_width, bottom_width, height, radius } = self.shape else { return 0.0; };
        if ![top_width, bottom_width, height, radius].into_iter().all(f32::is_finite)
            || !(top_width > 0.0 && bottom_width > top_width && height > 0.0 && radius > 0.0) { return 0.0; }
        // Erode the supporting trapezoid inward by r. The right-side arc
        // centers move left by r*k at the bottom and r/k at the top. Leave
        // at least half of either base between the opposite centers.
        let rise = f64::from(height);
        let run = 0.5 * (f64::from(bottom_width) - f64::from(top_width));
        let k = (rise.hypot(run) + run) / rise;
        radius.min(0.18 * height).min((0.25 * f64::from(bottom_width) / k) as f32)
            .min((0.25 * f64::from(top_width) * k) as f32)
    }

    /// Supporting sharp vertices in logical coordinates, from top-left clockwise.
    pub fn trapezoid_corners(self) -> Option<[[f32; 2]; 4]> {
        if let Some(light) = self.unrestricted_upward() { return light.trapezoid_corners(); }
        let (top_width, bottom_width, height) = match self.shape {
            UiLightShape::Trapezoid { top_width, bottom_width, height } |
            UiLightShape::RoundedTrapezoid { top_width, bottom_width, height, .. } => (top_width, bottom_width, height),
            _ => return None,
        };
        let [x, y] = self.center;
        let (t, b, h) = (0.5 * top_width, 0.5 * bottom_width, 0.5 * height);
        Some([[x-t,y-h], [x+t,y-h], [x+b,y+h], [x-b,y+h]])
    }

    /// A finite capsule with independently authored powers at its centerline
    /// endpoints. Radiance interpolates smoothly and stays constant on each
    /// cap. Equal powers use the ordinary segment; two zero powers omit it.
    pub fn graded_segment(id: u64, start: [f32; 2], end: [f32; 2], viewport: [f32; 2],
                          color: [f32; 3], stroke: f32, powers: [f32; 2]) -> Option<Self> {
        if powers.into_iter().any(|p| !p.is_finite() || p < 0.0) { return None; }
        let (center, end, power, low) = if powers[1] > powers[0] {
            (end, start, powers[1], powers[0])
        } else { (start, end, powers[0], powers[1]) };
        if power == 0.0 { return None; }
        let shape = if power == low { UiLightShape::Segment { end, stroke } }
            else { UiLightShape::GradedSegment { end, stroke, end_ratio: low / power } };
        let light = Self { id, center, viewport, color, power, shape };
        let gpu = light.gpu().ok()?;
        (gpu.position[..2] != gpu.position[2..]).then_some(light)
    }

    /// A finite emissive face between two vertical sections. Supply the
    /// already visible polygon: clip/split at the content mask before packing.
    /// Either side can close to a tip, provided the face has positive area.
    pub fn film_band(id: u64, left: [f32; 3], right: [f32; 3], viewport: [f32; 2],
                     color: [f32; 3], power: f32) -> Option<Self> {
        if power <= 0.0 { return None; }
        let center = [left[0].midpoint(right[0]), left[1].midpoint(right[1]).midpoint(left[2].midpoint(right[2]))];
        let light = Self { id, center, viewport, color, power, shape: UiLightShape::FilmBand { left, right } };
        light.gpu().ok().map(|_| light)
    }

    /// Keep source geometry and its fade origin intact, while hiding sources with
    /// no visible area. The renderer only receives actual viewport candidates.
    pub fn clipped_to(mut self, clip: [f32; 4]) -> Option<Self> {
        if let Some(light) = self.unrestricted_upward() { return light.clipped_to(clip).map(Self::upward); }
        let [left, top, right, bottom] = clip;
        if !clip.into_iter().all(f32::is_finite) || left >= right || top >= bottom { return None; }
        let [x, y] = self.center;
        self.shape = match self.shape {
            UiLightShape::Disc { radius } | UiLightShape::Ring { radius, .. } => {
                let (inner, outer) = match self.shape {
                    UiLightShape::Ring { stroke, .. } => (radius - stroke * 0.5, radius + stroke * 0.5),
                    _ => (0.0, radius),
                };
                if x + outer <= left || x - outer >= right || y + outer <= top || y - outer >= bottom { return None; }
                if x - outer >= left && x + outer <= right && y - outer >= top && y + outer <= bottom {
                    return self.gpu().ok().map(|_| self);
                }
                let min_dist = (x - x.clamp(left, right)).hypot(y - y.clamp(top, bottom));
                let max_dist = (x - left).abs().max((x - right).abs())
                    .hypot((y - top).abs().max((y - bottom).abs()));
                if min_dist >= outer || max_dist <= inner { return None; }
                if let UiLightShape::Ring { stroke, .. } = self.shape {
                    UiLightShape::ClippedRing { radius, stroke, clip }
                } else { UiLightShape::ClippedDisc { radius, clip } }
            }
            UiLightShape::Segment { end, stroke } | UiLightShape::FadedSegment { end, stroke }
            | UiLightShape::GradedSegment { end, stroke, .. }
            | UiLightShape::ComposerCorner { end, stroke, clip: None }
            | UiLightShape::MountedSegment { end, stroke, clip: None, .. } => {
                let r = stroke * 0.5;
                let [ex, ey] = end;
                let [l, t, h, b] = [x.min(ex) - r, y.min(ey) - r, x.max(ex) + r, y.max(ey) + r];
                if h <= left || l >= right || b <= top || t >= bottom { return None; }
                if l >= left && h <= right && t >= top && b <= bottom { return self.gpu().ok().map(|_| self); }
                if !Self::capsule_intersects_clip(self.center, end, r, clip) { return None; }
                if let UiLightShape::MountedSegment { plane_z, .. } = self.shape {
                    UiLightShape::MountedSegment { end, stroke, plane_z, clip: Some(clip) }
                } else if matches!(self.shape, UiLightShape::ComposerCorner { .. }) {
                    UiLightShape::ComposerCorner { end, stroke, clip: Some(clip) }
                } else if let UiLightShape::GradedSegment { end_ratio, .. } = self.shape {
                    UiLightShape::ClippedGradedSegment { end, stroke, end_ratio, clip }
                } else {
                    UiLightShape::ClippedSegment { end, stroke, faded: matches!(self.shape, UiLightShape::FadedSegment { .. }), clip }
                }
            }
            UiLightShape::FilmBand { left: a, right: b } => {
                // A horizontal crop can introduce extra vertices. Only the
                // producer has the whole strip and can split those intervals.
                if a[0] < left || b[0] > right || a[1].min(b[1]) < top || a[2].max(b[2]) > bottom {
                    return None;
                }
                self.shape
            }
            _ => return None,
        };
        self.gpu().ok().map(|_| self)
    }

    fn capsule_intersects_clip(start: [f32; 2], end: [f32; 2], r: f32, clip: [f32; 4]) -> bool {
        let edge = [end[0] - start[0], end[1] - start[1]];
        let span2 = edge[0] * edge[0] + edge[1] * edge[1];
        if !(span2 > 0.0 && r > 0.0) { return false; }
        let mut enter = 0.0_f32;
        let mut leave = 1.0_f32;
        for i in 0..2 {
            if edge[i] == 0.0 {
                if start[i] < clip[i] || start[i] > clip[i+2] { enter = f32::INFINITY; }
            } else {
                let a = (clip[i] - start[i]) / edge[i];
                let b = (clip[i+2] - start[i]) / edge[i];
                enter = enter.max(a.min(b));
                leave = leave.min(a.max(b));
            }
        }
        if enter <= leave { return true; }
        // For disjoint convex polygons the nearest pair is an endpoint and
        // an edge (one of the polygons here is just the segment).
        [start, end].into_iter().any(|[x,y]| {
            (x-x.clamp(clip[0],clip[2])).hypot(y-y.clamp(clip[1],clip[3])) < r
        }) || [[clip[0],clip[1]], [clip[0],clip[3]], [clip[2],clip[1]], [clip[2],clip[3]]]
            .into_iter().any(|[x,y]| {
                let d = [x-start[0], y-start[1]];
                let t = ((d[0]*edge[0]+d[1]*edge[1])/span2).clamp(0.0,1.0);
                (d[0]-edge[0]*t).hypot(d[1]-edge[1]*t) < r
            })
    }

    fn unclipped_shape(self) -> (UiLightShape, Option<[f32; 4]>) {
        use UiLightShape::*;
        match self.shape {
            ComposerCorner { end, stroke, clip } => (Segment { end, stroke }, clip),
            ClippedDisc { radius, clip } => (Disc { radius }, Some(clip)),
            ClippedRing { radius, stroke, clip } => (Ring { radius, stroke }, Some(clip)),
            ClippedSegment { end, stroke, faded, clip } => (
                if faded { FadedSegment { end, stroke } } else { Segment { end, stroke } }, Some(clip)),
            ClippedGradedSegment { end, stroke, end_ratio, clip } => (
                GradedSegment { end, stroke, end_ratio }, Some(clip)),
            shape => (shape, None),
        }
    }

    pub(crate) fn gpu(self) -> Result<GpuUiLight, String> {
        if let UiLightShape::MountedSegment { end, stroke, plane_z, clip } = self.shape {
            if !plane_z.is_finite() || plane_z <= 0.0 { return Err("invalid UI light plane".into()); }
            let shape = match clip {
                Some(clip) => UiLightShape::ClippedSegment { end, stroke, faded: false, clip },
                None => UiLightShape::Segment { end, stroke },
            };
            let mut gpu = Self { shape, ..self }.gpu()?;
            gpu.shape[0] = if crate::appearance::message_strip_target(self.id).is_some() { 2.75 } else { 2.5 };
            gpu.shape[1] = -plane_z;
            return Ok(gpu);
        }
        if let Some(light) = self.unrestricted_upward() {
            let mut gpu = light.gpu()?;
            // Fractional kind bit preserves the 64-byte ABI and every geometric lane.
            gpu.shape[0] += 0.25;
            return Ok(gpu);
        }
        let finite = self.center.into_iter().chain(self.viewport).chain(self.color).chain([self.power]).all(f32::is_finite);
        if !finite || self.viewport.into_iter().any(|v| v <= 0.0) || self.color.into_iter().any(|v| v < 0.0) || self.power < 0.0 {
            return Err("invalid UI light".into());
        }
        let h = self.viewport[1];
        let world = |p: [f32; 2]| [0.8 + (p[0] - self.viewport[0]) / h, 0.5 - p[1] / h];
        let in_range = |gpu: &GpuUiLight| bytemuck::cast_slice::<GpuUiLight, f32>(std::slice::from_ref(gpu))
            .iter().all(|v| v.abs() < UI_LIGHT_GPU_LIMIT);
        if let UiLightShape::FilmBand { left: a, right: b } = self.shape {
            if !(a.into_iter().chain(b).all(f32::is_finite) && a[0] < b[0]
                && a[1] <= a[2] && b[1] <= b[2] && (a[1] < a[2] || b[1] < b[2])) {
                return Err("invalid UI film band".into());
            }
            let [lx, lb] = world([a[0], a[2]]);
            let [rx, rb] = world([b[0], b[2]]);
            let lt = world([a[0], a[1]])[1];
            let rt = world([b[0], b[1]])[1];
            let lo = lb.min(rb);
            let hi = lt.max(rt);
            let area = (rx-lx)*(0.5*(lt-lb)+0.5*(rt-rb));
            let gpu = GpuUiLight { position: [lx, lb, rx, rb], shape: [5.0, lt, rt, h.recip()],
                color: [self.color[0], self.color[1], self.color[2], self.power], params: [lx, lo, rx, hi] };
            if !in_range(&gpu) || !(rx > lx && area > 0.0 && area.is_finite())
                || !(rx-lx).hypot(hi-lo).powi(2).is_finite() {
                return Err("UI film band exceeds GPU range".into());
            }
            return Ok(gpu);
        }
        let center = world(self.center);
        let (shape, clip) = self.unclipped_shape();
        let (kind, end, radius_or_fade, stroke) = match shape {
            UiLightShape::Disc { radius } if radius.is_finite() && radius > 0.0 => (0.0, center, radius / h, 0.0),
            UiLightShape::Ring { radius, stroke } if radius.is_finite() && stroke.is_finite() && radius > 0.0 && stroke > 0.0 && stroke < radius * 2.0 => (1.0, center, radius / h, stroke / h),
            UiLightShape::Segment { end, stroke } | UiLightShape::FadedSegment { end, stroke }
                if end.into_iter().all(f32::is_finite) && stroke.is_finite() && stroke > 0.0 && end != self.center => {
                    let profile = if matches!(self.shape, UiLightShape::ComposerCorner { .. }) {
                        -UI_LIGHT_MAX_STANDOFF_PX / h
                    } else if matches!(shape, UiLightShape::FadedSegment { .. }) { 1.0 } else { 0.0 };
                    (2.0, world(end), profile, stroke / h)
                }
            UiLightShape::GradedSegment { end, stroke, end_ratio }
                if end.into_iter().all(f32::is_finite) && stroke.is_finite() && stroke > 0.0
                    && (0.0..1.0).contains(&end_ratio) && world(end) != center => {
                    // 0 = uniform, 1 = legacy ID250 fade, 2 = graded to zero.
                    let profile = if end_ratio == 0.0 { 2.0 } else { end_ratio };
                    (2.0, world(end), profile, stroke / h)
                }
            UiLightShape::Trapezoid { top_width, bottom_width, height } |
            UiLightShape::RoundedTrapezoid { top_width, bottom_width, height, .. }
                if [top_width, bottom_width, height].into_iter().all(f32::is_finite)
                    && top_width > 0.0 && bottom_width > top_width && height > 0.0 => {
                    let mounted = self.id == Self::TOPBAR_TAB_ID;
                    let (kind, extra) = if matches!(shape, UiLightShape::RoundedTrapezoid { .. }) {
                        let radius = self.trapezoid_corner_radius() / h;
                        if radius <= 0.0 { return Err("invalid UI light fillet".into()); }
                        (4.0, if mounted { radius } else { -radius })
                    } else {
                        (3.0, if mounted { Self::TOPBAR_TAB_STANDOFF / h } else { 0.0 })
                    };
                    (kind, [0.5 * (bottom_width / h), extra], 0.5 * (top_width / h), 0.5 * (height / h))
                }
            _ => return Err("invalid UI light shape".into()),
        };
        let trapezoid = kind >= 3.0;
        let mut bounds = if trapezoid {
            [center[0]-end[0], center[1]-stroke, center[0]+end[0], center[1]+stroke]
        } else {
            let margin = if kind == 2.0 { stroke*0.5 } else { radius_or_fade+stroke*0.5 };
            [center[0].min(end[0])-margin,center[1].min(end[1])-margin,center[0].max(end[0])+margin,center[1].max(end[1])+margin]
        };
        if let Some([l, t, r, b]) = clip {
            if ![l,t,r,b].into_iter().all(f32::is_finite) || l >= r || t >= b {
                return Err("invalid UI light clip".into());
            }
            let lo = world([l,b]);
            let hi = world([r,t]);
            bounds = [bounds[0].max(lo[0]),bounds[1].max(lo[1]),bounds[2].min(hi[0]),bounds[3].min(hi[1])];
            if bounds[0] >= bounds[2] || bounds[1] >= bounds[3] {
                return Err("UI light outside clip".into());
            }
        }
        let gpu = GpuUiLight { position: [center[0], center[1], end[0], end[1]], shape: [kind, radius_or_fade, stroke, h.recip()], color: [self.color[0], self.color[1], self.color[2], self.power], params: bounds };
        if !in_range(&gpu) || (kind != 2.0 && radius_or_fade <= 0.0) || (kind != 0.0 && stroke <= 0.0) || (trapezoid && end[0] <= radius_or_fade) {
            return Err("UI light exceeds GPU range".into());
        }
        Ok(gpu)
    }
}

/// A local emissive cross.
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
    /// Cross center (world XY), emitter plane Z, and long half-extent.
    pub position: [f32; 4],
    /// World-space rotation cosine/sine, short half-extent, and power.
    pub shape: [f32; 4],
    /// Attachment primitive index (u32::MAX if absent), XY scale as f32 bits, coloured light count.
    pub indices: [u32; 4],
}

impl GpuUiMaterial {
    pub(crate) fn from_snapshot(snapshot: UiMaterialSnapshot, button_index: u32) -> Self {
        let mut gpu = Self { position: [0.0, 0.0, UI_EMITTER_PLANE_Z, 0.0], shape: [0.0; 4], indices: [button_index, 1.0f32.to_bits(), 1.0f32.to_bits(), 0] };
        if let Some(e) = snapshot.emission {
            gpu.indices[1] = e.scale[0].to_bits();
            gpu.indices[2] = e.scale[1].to_bits();
            let h = e.viewport[1];
            let (sin, cos) = e.rotation.sin_cos();
            gpu.position = [0.8 + (e.center[0] - e.viewport[0]) / h, 0.5 - e.center[1] / h, UI_EMITTER_PLANE_Z, e.size * 0.30 / h];
            // Logical Y points down; the optical plane's Y points up.
            gpu.shape = [cos, -sin, (e.size * 0.06).max(1.0) * 0.5 / h, e.power.min(1.0e4)];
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
#[path = "composer_lamp_mount_tests.rs"]
mod composer_lamp_mount_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn upward_tag_preserves_finite_shape_profile_clip_and_gpu_abi() {
        use super::*;
        let viewport = [200., 160.];
        let segment = UiLight::graded_segment(13, [20., 90.], [80., 90.], viewport,
            UI_GOLD, 2., [1.65, 0.5]).unwrap();
        let clip = [30., 0., 70., 91.];
        let clipped = segment.clipped_to(clip).unwrap();
        let tab = UiLight::topbar_tab(60., [0., 91.], viewport, 80.).unwrap();
        for lamp in [segment, clipped, tab] {
            let ordinary = lamp.gpu().unwrap();
            let upward = lamp.upward().gpu().unwrap();
            assert_eq!(upward.shape[0], ordinary.shape[0] + 0.25);
            assert_eq!(upward.shape[1..], ordinary.shape[1..]);
            assert_eq!(upward.position, ordinary.position);
            assert_eq!(upward.params, ordinary.params);
            assert_eq!(upward.color, ordinary.color);
            assert_eq!(lamp.upward().upward(), lamp.upward());
        }
        assert_eq!(segment.upward().clipped_to(clip), Some(clipped.upward()));
        assert_eq!(tab.upward().trapezoid_corners(), tab.trapezoid_corners());
        assert_eq!(std::mem::size_of::<GpuUiLight>(), 64);
        // A colliding ID alone has no emission-direction meaning.
        assert_eq!(UiLight { id: 9044, ..segment }.gpu().unwrap().shape[0], 2.);
    }
    use super::*;

    #[test]
    fn attenuation_metadata_spans_sixteen_lanes_after_real_lights() {
        for count in [0usize, 1, 15, 16, 17, 33] {
            let lamp = UiLight::topbar_tab(80.0, [10.0, 20.0], [160.0, 120.0], 40.0).unwrap().gpu().unwrap();
            let mut packed = vec![lamp; count];
            let values: Vec<_> = (0..count).map(|i| i as f32 + 0.25).collect();
            append_light_attenuations(&mut packed, &values);
            assert_eq!(packed.len(), light_storage_blocks(count).unwrap());
            for (id, expected) in values.iter().enumerate() {
                let lanes: &[f32] = bytemuck::cast_slice(&packed[count + id / 16..count + id / 16 + 1]);
                assert_eq!(lanes[id % 16], *expected);
            }
            assert_eq!(std::mem::size_of::<GpuUiLight>(), 64);
        }
        assert_eq!(light_storage_blocks(usize::MAX), None);
    }

    #[test]
    fn resolve_spans_keep_disabled_slots_and_use_effective_clip_bounds() {
        let disc = UiLight {
            id: 1, center: [50.0, 50.0], viewport: [100.0, 100.0], color: UI_BLUE,
            power: 1.0, shape: UiLightShape::Disc { radius: 30.0 },
        };
        let visible = disc.clipped_to([50.0, 40.0, 70.0, 60.0]).unwrap().gpu().unwrap();
        let tail = UiLight { center: [90.0, 80.0], ..disc }.gpu().unwrap();
        let dark = UiLight { power: 0.0, ..disc }.gpu().unwrap();
        let black = UiLight { color: [0.0; 3], ..disc }.gpu().unwrap();
        let mut lights = [dark; 10];
        lights[1] = black;
        lights[4] = visible;
        lights[8] = visible;
        lights[9] = tail;
        let spans = UiLightSpans::from_gpu(&lights);
        assert_eq!(UiLightSpans::from_gpu(&lights[..8]).width, 0);
        assert_eq!(spans.width, 3);
        assert_eq!(spans.bounds, [UiLightSpans::EMPTY, visible.params, visible.params, tail.params]);
        assert_ne!(visible.params, disc.gpu().unwrap().params);
        assert_eq!(spans.max_pixel, 1. / 100.);
        let mut mixed = lights;
        mixed[9] = UiLight { viewport: [100., 80.], ..disc }.gpu().unwrap();
        assert_eq!(UiLightSpans::from_gpu(&mixed).max_pixel, 1. / 80.);

        lights[5] = tail;
        assert_eq!(UiLightSpans::from_gpu(&lights).bounds[1], [
            visible.params[0].min(tail.params[0]), visible.params[1].min(tail.params[1]),
            visible.params[2].max(tail.params[2]), visible.params[3].max(tail.params[3]),
        ]);
    }

    #[test]
    fn resolve_span_boundary_includes_square_footprint_and_rounded_ties() {
        // Mirrors the shader's outward comparisons, also used by lens_light_aabb.
        let misses = |[lx, ly, hx, hy]: [f32; 4], [x, y]: [f32; 2], width: f32, aperture: f32| {
            let margin = aperture.max(0.5 * width);
            let outside = |p: f32, lo: f32, hi: f32| {
                let scale = lo.abs().max(hi.abs()).max(margin);
                let reach = margin + (scale * 9.536743e-7 + 1.0e-37);
                p < lo - reach || p > hi + reach
            };
            lx > hx || ly > hy || (margin < 1.0e30 && (outside(x, lx, hx) || outside(y, ly, hy)))
        };
        let bounds = [-0.1, -0.1, 0.1, 0.1];
        let edge = 0.1_f32 + 0.2;
        assert!(edge - bounds[2] > 0.2); // A gap comparison would reject the rounded tie.
        assert!(!misses(bounds, [edge, 0.0], 0.4, 0.1));
        assert!(!misses(bounds, [-edge, -edge], 0.1, 0.2));
        assert!(!misses(bounds, [edge.next_up(), 0.0], 0.4, 0.1));
        assert!(misses(bounds, [0.301, 0.0], 0.4, 0.1));
        assert!(misses(UiLightSpans::EMPTY, [0.0, 0.0], 1.0, f32::MAX));
        assert!(!misses(bounds, [0.0, 0.0], 1.0, f32::MAX));
    }

    #[test]
    fn film_band_packs_exact_vertices_bounds_and_tip_in_64_bytes() {
        let a = [64.0, 72.0, 112.0];
        let b = [128.0, 104.0, 104.0];
        let c = [160.0, 86.0, 122.0];
        let viewport = [256.0; 2];
        let color = [1.0, 0.35, 0.02];
        let film = UiLight::film_band(6150, a, b, viewport, color, 0.08).unwrap();
        assert_eq!(std::mem::size_of::<GpuUiLight>(), 64);
        let GpuUiLight { position, shape, color: rgb_power, params } = film.gpu().unwrap();
        assert_eq!(position, [0.8 - 192.0/256.0, 0.5 - 112.0/256.0, 0.8 - 128.0/256.0, 0.5 - 104.0/256.0]);
        assert_eq!(shape, [5.0, 0.5 - 72.0/256.0, position[3], 1.0/256.0]);
        assert_eq!(rgb_power, [1.0, 0.35, 0.02, 0.08]);
        assert_eq!(params, [position[0], position[1], position[2], shape[1]]);
        let next = UiLight::film_band(6151, b, c, viewport, color, 0.08).unwrap().gpu().unwrap();
        assert_eq!(next.position[..2], position[2..]);
        assert_eq!(next.shape[1], shape[2]);
        assert_eq!(film.clipped_to([64.0, 72.0, 128.0, 112.0]), Some(film));
        assert!(film.clipped_to([65.0, 72.0, 128.0, 112.0]).is_none());
        let mut retired = film;
        retired.power = 0.0;
        assert_eq!(retired.gpu().unwrap().color[3], 0.0);
    }

    #[test]
    fn film_band_rejects_empty_or_malformed_inputs() {
        let a = [64.0, 72.0, 112.0];
        let b = [128.0, 104.0, 104.0];
        let v = [256.0; 2];
        let rgb = [1.0, 0.35, 0.02];
        for (a,b) in [(a,a), (b,a), ([64.0, 72.0, 72.0],b), ([64.0, 92.0, 72.0],b),
            (a,[128.0, 112.0, 100.0]), ([f32::NAN, 72.0, 112.0],b), (a,[128.0, 100.0, f32::INFINITY])] {
            assert!(UiLight::film_band(0, a, b, v, rgb, 0.08).is_none());
        }
        for (v, rgb, power) in [(v,rgb,0.0), (v,rgb,-1.0), (v,rgb,f32::NAN), (v,rgb,f32::INFINITY),
            ([256.0, 0.0],rgb,0.08), ([256.0, f32::MAX],rgb,0.08), (v,[-1.0, 1.0, 1.0],0.08)] {
            assert!(UiLight::film_band(0, a, b, v, rgb, power).is_none());
        }
        let mut invalid = UiLight::film_band(0, a, b, v, rgb, 0.08).unwrap();
        invalid.shape = UiLightShape::FilmBand { left: b, right: a };
        assert!(invalid.gpu().is_err());
    }

    #[test]
    #[ignore = "explicit headless readback on a hardware Vulkan GPU"]
    fn film_band_vulkan() {
        use crate::{glass_surface::{ChatGlassSurface, GlassSurface}, panel::{Control::*, PanelEdit},
            renderer::{RenderOptions, Renderer}};
        const W: u32 = 512;
        const H: u32 = 256;
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN, ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let info = adapter.get_info();
        assert_eq!(info.backend, wgpu::Backend::Vulkan);
        assert_ne!(info.device_type, wgpu::DeviceType::Cpu);
        eprintln!("Film GPU: {} ({})", info.name, info.driver_info);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()), ..Default::default()
        })).unwrap();
        let size = wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 };
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let target = device.create_texture(&wgpu::TextureDescriptor { label: Some("film fixture"), size,
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, view_formats: &[] });
        let view = target.create_view(&Default::default());
        let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("film readback"),
            size: u64::from(4*W*H), usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut r = pollster::block_on(Renderer::new_shared(&adapter, device.clone(), queue.clone(), W, H, format,
            RenderOptions::default(), false)).unwrap();
        let finish = |r: &Renderer| match r.finish() {
            Ok(error) => assert!(error.is_none(), "{error:?}"),
            Err(error) => {
                eprintln!("film GPU completion unknown, retaining fixture: {error}");
                loop { std::thread::park(); }
            }
        };
        let draw = |r: &mut Renderer, label: &str| {
            let rendered = r.render_into(false, false, &view);
            if rendered.is_err() { finish(r); }
            rendered.unwrap();
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let mut copy = device.create_command_encoder(&Default::default());
            copy.copy_texture_to_buffer(wgpu::TexelCopyTextureInfo { texture: &target, mip_level: 0,
                origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All }, wgpu::TexelCopyBufferInfo {
                buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4*W), rows_per_image: Some(H) }
            }, size);
            queue.submit([copy.finish()]);
            let (tx, rx) = std::sync::mpsc::channel();
            buffer.map_async(wgpu::MapMode::Read, .., move |result| { let _ = tx.send(result); });
            finish(r);
            rx.try_recv().expect("completed readback callback").unwrap();
            assert!(pollster::block_on(scope.pop()).is_none());
            let data = buffer.get_mapped_range(..).unwrap();
            let rgb = crate::capture::rgb(&data, W, H, false).unwrap();
            drop(data);
            buffer.unmap();
            if let Some(dir) = std::env::var_os("PION_FILM_EVIDENCE_DIR") {
                crate::capture::write_ppm(&std::path::PathBuf::from(dir).join(format!("{label}.ppm")), W, H, &rgb, format, 1).unwrap();
            }
            rgb
        };
        let [w,h] = [W as f32, H as f32];
        r.set_composer_visible(false);
        assert_eq!(r.set_chat_glass(&[ChatGlassSurface { surface: GlassSurface { x: 32.0, y: 50.0,
            width: 448.0, height: 150.0, corner_radius: 12.0, viewport_width: w, viewport_height: h },
            clip: [32.0, 50.0, 480.0, 200.0] }]), Ok(true));
        for (control,value) in [(Glass,1.0), (Opacity,0.0), (BackgroundBlur,0.0), (ReflectionStrength,0.0),
            (ReflectionRoughness,0.35), (AntiAlias,0.0), (Sharpen,0.0), (Exposure,0.0)] {
            r.apply_panel_edit(PanelEdit::scalar(control,value)).unwrap();
        }
        assert!(r.update_media_background(1,1,1,1,&[10,13,18,255]).unwrap());
        let base = draw(&mut r,"base");
        r.apply_panel_edit(PanelEdit::scalar(ReflectionStrength,0.8)).unwrap();
        let rough_base = draw(&mut r,"rough-base");
        r.apply_panel_edit(PanelEdit::scalar(ReflectionRoughness,0.0)).unwrap();
        let delta_base = draw(&mut r,"delta-base");
        r.apply_panel_edit(PanelEdit::scalar(ReflectionStrength,0.0)).unwrap();
        r.apply_panel_edit(PanelEdit::scalar(ReflectionRoughness,0.35)).unwrap();
        // Producer's visible mask starts at x=90.5 and ends at y=124.
        let mask = [90.5,100.0,340.0,124.0];
        let make = |id,a,b,rgb| UiLight::film_band(id,a,b,[w,h],rgb,0.10).unwrap().clipped_to(mask).unwrap();
        let (a,b,c) = ([90.5,118.0,124.0], [130.5,116.0,124.0], [170.5,114.0,124.0]);
        let gold = [1.0,0.45,0.04];
        let blue = [0.04,0.30,1.0];
        let lamps = [make(6150,a,b,gold), make(6151,b,c,gold),
            make(6152,[280.5,116.0,124.0],[312.5,124.0,124.0],blue)];
        assert_eq!(r.set_ui_lights(&lamps), Ok(true));
        let direct = draw(&mut r,"direct");
        let code = |f: &[u8], x, y, c| f[3*(y*W+x) as usize+c];
        let linear = |f: &[u8], x, y, c| pion_ui::color::srgb_to_linear(f32::from(code(f,x,y,c))/255.0);
        let core = |x,y,c| linear(&direct,x,y,c)-linear(&base,x,y,c);
        let cover = [core(90,121,0), core(130,121,0), core(311,123,2), core(312,123,2)];
        eprintln!("Film direct: half-edge, join, penultimate, tip = {cover:?}");
        for (actual,expected) in cover.into_iter().zip([0.05,0.10,0.025,0.003125]) {
            assert!((actual-expected).abs() < 0.002, "linear core {actual} vs {expected}");
        }
        for y in 0..H {
            for x in 0..W {
                if !(90..=312).contains(&x) || !(114..124).contains(&y) || (171..280).contains(&x) {
                    for c in 0..3 { assert_eq!(code(&direct,x,y,c),code(&base,x,y,c), "escaped direct at {x},{y}"); }
                }
            }
        }
        assert_eq!(r.set_ui_lights(&lamps), Ok(false));
        assert!(!r.needs_frame(false));
        // Split vs unsplit collinear polygon: no additive seam or pixel gap.
        assert_eq!(r.set_ui_lights(&[make(6150,a,c,gold), lamps[2]]), Ok(true));
        let whole = draw(&mut r,"whole");
        assert!(whole.iter().zip(&direct).all(|(a,b)| a.abs_diff(*b) <= 1));
        assert_eq!(r.set_ui_lights(&lamps), Ok(true));
        r.apply_panel_edit(PanelEdit::scalar(ReflectionStrength,0.8)).unwrap();
        let reflected = draw(&mut r,"rough");
        let off_core = [(130,0),(292,2)].map(|(x,c)| {
            i16::from(code(&reflected,x,125,c))-i16::from(code(&rough_base,x,125,c))
        });
        eprintln!("Film off-core rough R (SDR code increments gold/blue): {off_core:?}");
        assert!(off_core.into_iter().all(|r| r >= 4));
        r.apply_panel_edit(PanelEdit::scalar(ReflectionRoughness,0.0)).unwrap();
        let delta = draw(&mut r,"delta");
        for (x,c) in [(130,0),(292,2)] {
            assert_eq!(code(&delta,x,125,c),code(&delta_base,x,125,c),"delta outside the footprint");
            assert!(code(&delta,x,122,c) > code(&direct,x,122,c),"missing finite delta return");
        }
        assert_eq!(r.set_ui_lights(&[]), Ok(true));
        assert!(draw(&mut r,"retired") == delta_base, "stale direct or reflected film");
        assert_eq!(r.set_ui_lights(&[]), Ok(false));
        finish(&r);
    }

    #[test]
    fn gpu_conversion_uses_logical_canvas_and_preserves_index() {
        let empty = GpuUiMaterial::from_snapshot(UiMaterialSnapshot::default(), 17);
        assert_eq!(empty.position, [0.0, 0.0, 0.495, 0.0]);
        assert_eq!(empty.shape, [0.0; 4]);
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
        let mut dark = snapshot;
        dark.emission.as_mut().unwrap().power = 0.0;
        let dark_gpu = GpuUiMaterial::from_snapshot(dark, 7);
        assert_eq!(dark_gpu.shape[3], 0.0);
        let mut rotated = snapshot;
        rotated.emission.as_mut().unwrap().rotation = 0.3;
        rotated.emission.as_mut().unwrap().scale = [1.2, 0.8];
        let gpu = GpuUiMaterial::from_snapshot(rotated, 7);
        assert!(gpu.shape[0] > 0.0 && gpu.shape[1] < 0.0, "GPUI and world rotation must share the same geometry");
        assert_eq!(gpu.indices, [7, 1.2f32.to_bits(), 0.8f32.to_bits(), 0]);
        assert_eq!(std::mem::size_of::<GpuUiMaterial>(), 48);
    }

    #[test]
    fn coloured_light_conversion_and_validation() {
        let mut light = UiLight { id: 4, center: [400.0, 300.0], viewport: [800.0, 600.0], color: [0.1, 0.3, 1.0], power: 3.0, shape: UiLightShape::Ring { radius: 30.0, stroke: 4.0 } };
        let gpu = light.gpu().unwrap();
        assert_eq!(std::mem::size_of::<GpuUiLight>(), 64);
        assert_eq!(gpu.shape, [1.0, 30.0 / 600.0, 4.0 / 600.0, 1.0 / 600.0]);
        assert_eq!(gpu.color, [0.1, 0.3, 1.0, 3.0]);
        light.shape = UiLightShape::Disc { radius: 5.0 };
        assert_eq!(light.gpu().unwrap().shape[0], 0.0);
        let end = [420.0, 350.0];
        light.shape = UiLightShape::Segment { end, stroke: 2.0 };
        let uniform = light.gpu().unwrap();
        assert_eq!(uniform.shape, [2.0, 0.0, 2.0 / 600.0, 1.0 / 600.0]);
        light.shape = UiLightShape::FadedSegment { end, stroke: 2.0 };
        let faded = light.gpu().unwrap();
        assert_eq!(faded.shape, [2.0, 1.0, 2.0 / 600.0, 1.0 / 600.0]);
        assert_eq!(faded.position, uniform.position);
        assert_eq!(faded.params, uniform.params);
        assert_eq!(faded.color, uniform.color);
        light.shape = UiLightShape::Segment { end: light.center, stroke: 2.0 };
        assert!(light.gpu().is_err());
        light.shape = UiLightShape::FadedSegment { end: light.center, stroke: 2.0 };
        assert!(light.gpu().is_err());
        light.shape = UiLightShape::Ring { radius: 2.0, stroke: 4.0 };
        assert!(light.gpu().is_err());
        light.shape = UiLightShape::Disc { radius: 5.0 };
        light.color[0] = f32::NAN;
        assert!(light.gpu().is_err());
    }

    #[test]
    fn graded_segment_packs_one_capsule_and_preserves_authored_powers_through_clip() {
        let (a, b, viewport) = ([20.0, 30.0], [80.0, 60.0], [120.0, 100.0]);
        let make = |powers| UiLight::graded_segment(9100, a, b, viewport, [0.2, 0.5, 1.0], 4.0, powers);
        assert_eq!(std::mem::size_of::<GpuUiLight>(), 64);
        let lamp = make([1.0, 4.0]).unwrap();
        let gpu = lamp.gpu().unwrap();
        assert_eq!((lamp.center, lamp.power), (b, 4.0));
        assert_eq!(gpu.shape, [2.0, 0.25, 0.04, 0.01]);
        let cut = lamp.clipped_to([31.0, 0.0, 72.0, 100.0]).unwrap().gpu().unwrap();
        assert_eq!((cut.position, cut.shape, cut.color), (gpu.position, gpu.shape, gpu.color));
        assert!(cut.params[0] > gpu.params[0] && cut.params[2] < gpu.params[2]);
        assert!(lamp.clipped_to([20.0, 50.0, 30.0, 60.0]).is_none());
        assert_eq!(make([4.0, 0.0]).unwrap().gpu().unwrap().shape[1], 2.0);
        assert_eq!(make([4.0, 4.0]).unwrap().gpu().unwrap().shape[1], 0.0);
        for powers in [[0.0; 2], [-1.0, 1.0], [f32::NAN, 1.0], [1.0, f32::INFINITY]] {
            assert!(make(powers).is_none());
        }
        assert!(UiLight::graded_segment(9100, a, a, viewport, [1.0; 3], 4.0, [1.0, 0.0]).is_none());
        assert!(UiLight::graded_segment(9100, a, b, [120.0, 0.0], [1.0; 3], 4.0, [1.0, 0.0]).is_none());
        assert!(UiLight::graded_segment(9100, a, b, viewport, [1.0; 3], 0.0, [1.0, 0.0]).is_none());
    }

    #[test]
    fn clipped_rail_lights_keep_source_and_fade_origin() {
        let light = UiLight { id: 100, center: [58.0, 112.0], viewport: [800.0, 400.0],
            color: [1.0;3], power: 1.0, shape: UiLightShape::Ring { radius: 23.125, stroke: 1.75 } };
        let partial = light.clipped_to([0.0, 24.0, 117.0, 100.0]).unwrap().gpu().unwrap();
        let full = light.gpu().unwrap();
        assert_eq!(partial.position, full.position);
        assert_eq!(partial.shape, full.shape);
        assert_eq!(partial.params[1], 0.5 - 100.0 / 400.0);
        assert!(light.clipped_to([0.0, 24.0, 117.0, 88.0]).is_none());
        assert!(light.clipped_to([57.0, 111.0, 59.0, 113.0]).is_none());
        let tail = UiLight { shape: UiLightShape::FadedSegment { end: [58.0, 144.0], stroke: 0.6 }, ..light };
        let clipped = tail.clipped_to([0.0, 120.0, 117.0, 140.0]).unwrap().gpu().unwrap();
        assert_eq!(clipped.position, tail.gpu().unwrap().position);
        assert_eq!(clipped.shape[1], 1.0);
        assert!(clipped.params[1] > tail.gpu().unwrap().params[1]);
        let diagonal = UiLight { center: [0.0, 0.0], shape: UiLightShape::Segment { end: [100.0, 100.0], stroke: 0.6 }, ..light };
        assert!(diagonal.clipped_to([8.0, 90.0, 10.0, 100.0]).is_none());
        assert!(diagonal.clipped_to([10.0, 10.0, 20.0, 20.0]).is_some());
        assert_eq!(std::mem::size_of::<GpuUiLight>(), 64);
    }

    #[test]
    fn topbar_trapezoid_packs_world_bounds_and_keeps_light_abi() {
        let mut tab = UiLight::topbar_tab(200.0, [0.0, 91.0], [800.0, 800.0], 88.0).unwrap();
        assert_eq!(tab.id, 9000);
        assert_eq!(tab.power, 7.48);
        assert_eq!(tab.trapezoid_corners().unwrap(), [[176.0,85.5], [224.0,85.5], [240.0,91.0], [160.0,91.0]]);
        let gpu = tab.gpu().unwrap();
        assert_eq!(std::mem::size_of::<GpuUiLight>(), 64);
        assert_eq!(tab.trapezoid_corner_radius(), 0.8);
        assert_eq!(gpu.position[2..], [0.05, 0.8 / 800.0]);
        assert_eq!(gpu.shape, [4.0, 0.03, 0.0034375, 0.00125]);
        let [x, y, b, radius] = gpu.position;
        let h = gpu.shape[2];
        assert_eq!(gpu.params, [x-b, y-h, x+b, y+h]);
        let relocated = UiLight { id: 42, ..tab };
        assert_eq!(relocated.trapezoid_corner_radius(), tab.trapezoid_corner_radius());
        assert_eq!(relocated.trapezoid_corners(), tab.trapezoid_corners());
        let unmounted = relocated.gpu().unwrap();
        assert_eq!(unmounted.position, [x, y, b, -radius]);
        assert_eq!(unmounted.shape, gpu.shape);
        assert_eq!(unmounted.params, gpu.params);
        let sharp = UiLight { shape: UiLightShape::Trapezoid { top_width: 48.0, bottom_width: 80.0, height: 5.5 }, ..tab };
        assert_eq!(sharp.trapezoid_corner_radius(), 0.0);
        assert_eq!(sharp.gpu().unwrap().position, [x, y, b, 0.08]);
        assert_eq!(sharp.gpu().unwrap().shape, [3.0, 0.03, 0.0034375, 0.00125]);
        assert_eq!(gpu.color, [0.30, 0.80, 1.0, 7.48]);
        for (top_width, bottom_width, height) in [(0.0,80.0,2.0), (80.0,48.0,2.0), (48.0,80.0,0.0), (48.0,f32::INFINITY,2.0)] {
            tab.shape = UiLightShape::Trapezoid { top_width, bottom_width, height };
            assert!(tab.gpu().is_err());
        }
    }

    #[test]
    fn rounded_tab_radius_shrinks_and_leaves_straight_edges() {
        for (bar_height, slot_width) in [(91.0, 8.0), (2.25, 80.0), (91.0, 0.125), (1.3125, 0.25)] {
            let tab = UiLight::topbar_tab(4.0, [0.0, bar_height], [128.0; 2], slot_width).unwrap();
            let [[tl, ty], [tr, _], [br, by], _] = tab.trapezoid_corners().unwrap();
            let h = by - ty;
            let r = tab.trapezoid_corner_radius();
            let run = br - tr;
            let k = (h.hypot(run) + run) / h;
            assert!(r > 0.0 && r < 0.8 && r <= 0.18*h + 1.0e-6);
            assert!(2.0*r*k < slot_width && 2.0*r/k < tr-tl && 2.0*r < h);
            assert_eq!(tab.gpu().unwrap().position[3], r/128.0);
        }
        let short = UiLight::topbar_tab(4.0, [0.0, 2.25], [128.0; 2], 80.0).unwrap();
        assert_eq!(short.trapezoid_corner_radius(), 0.18 * 2.25);
        let tab = UiLight::topbar_tab(4.0, [0.0, 91.0], [128.0; 2], 80.0).unwrap();
        let narrow = UiLight { shape: UiLightShape::RoundedTrapezoid { top_width: 0.1, bottom_width: 1.0, height: 9.0, radius: 0.8 }, ..tab };
        assert!((0.0..0.03).contains(&narrow.trapezoid_corner_radius()) && narrow.gpu().is_ok());
        let bad = UiLight { shape: UiLightShape::RoundedTrapezoid { top_width: 48.0, bottom_width: 80.0, height: 5.5, radius: f32::NAN }, ..tab };
        assert!(bad.gpu().is_err());
        let disc = UiLight { shape: UiLightShape::Disc { radius: 1.0 }, ..tab };
        assert_eq!(disc.trapezoid_corner_radius(), 0.0);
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
