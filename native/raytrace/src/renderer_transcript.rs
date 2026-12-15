//! Independent same-frame replay bands for the shared Screen through-path.
//! The fast path starts from wallpaper; the layered path starts each band's
//! paint from its composed optical underlay. Only admitted source rects copy.
use super::*;
use crate::gpu_timings::{GpuFrame, Stage};
use pion_ui::replay_atlas::{ReplayAtlas, local_bytes};

type LegacyReplay<'a> = Box<dyn FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView) -> Result<(), String> + 'a>;
type SourceReplay<'a> = Box<dyn FnMut(&mut wgpu::CommandEncoder, &wgpu::TextureView, u32) -> Result<(), String> + 'a>;
pub(super) enum Replay<'a> { Legacy(Option<LegacyReplay<'a>>), Independent(SourceReplay<'a>) }

const SOURCE_LOWER: u32 = 1;
const SOURCE_TOPBAR: u32 = 2;
const SOURCE_FOREGROUND: u32 = 4;
pub(super) const SOURCE_SIDEBAR: u32 = 8;

// Bounds are in physical raster coordinates, in [left, top, right, bottom]
// order. Keep the old gate when AABBs (including the pixel margin) may meet.
fn disjoint(a: [f64; 4], b: [f64; 4]) -> bool {
    a.into_iter().chain(b).all(f64::is_finite)
        && (a[2] <= b[0] || b[2] <= a[0] || a[3] <= b[1] || b[3] <= a[1])
}

fn projected_bounds([l, b, r, t]: [f32; 4], (w, h): (u32, u32), margin: f64) -> [f64; 4] {
    let x = |v: f32| f64::from(w) + (f64::from(v) - f64::from(0.8_f32)) * f64::from(h);
    let y = |v: f32| (0.5 - f64::from(v)) * f64::from(h);
    [x(l) - margin, y(t) - margin, x(r) + margin, y(b) + margin]
}

fn raster_bounds([x, y, w, h]: [u32; 4]) -> [f64; 4] {
    let (x, y) = (f64::from(x), f64::from(y));
    [x, y, x + f64::from(w), y + f64::from(h)]
}

fn local_rect([x, y, w, h]: [u32; 4], size: (u32, u32)) -> bool {
    w != 0 && h != 0 && x.checked_add(w).is_some_and(|v| v <= size.0)
        && y.checked_add(h).is_some_and(|v| v <= size.1)
}

fn surface_bounds(s: crate::glass_surface::GlassSurface) -> Option<[f32; 4]> {
    let ([x, y], [w, h], _) = s.world_geometry().ok()?;
    Some([x - w, y - h, x + w, y + h])
}

pub(super) struct Paint<'a> {
    // Accepted popup guide ID; zero disables the independent foreground slot.
    pub(super) foreground_id: u32,
    pub(super) request_depth: Option<f32>,
    // Physical scissor and packed front depth. Sidebar seeds the seat's wall
    // Frost directly and never occupies a replay atlas row or mip layer.
    pub(super) sidebar: Option<([u32; 4], f32)>,
    pub(super) replay: Replay<'a>,
}
#[derive(Clone, Copy, Default)]
pub(super) struct ReplayCrops {
    pub(super) lower: [u32; 4],
    pub(super) topbar: [u32; 4],
    pub(super) foreground: [u32; 4],
}

impl ReplayCrops {
    pub(super) fn atlas(self) -> Option<ReplayAtlas> {
        let size = |rect: [u32; 4]| (rect != [0; 4]).then_some([rect[2], rect[3]]);
        ReplayAtlas::new_with_foreground(size(self.lower), size(self.topbar), size(self.foreground))
    }

    fn copies(self, atlas: ReplayAtlas) -> impl Iterator<Item = ([u32; 4], u32, u32)> {
        [(self.lower, atlas.lower_y, SOURCE_LOWER), (self.topbar, atlas.topbar_y, SOURCE_TOPBAR),
            (self.foreground, atlas.foreground_y, SOURCE_FOREGROUND)]
            .into_iter().filter_map(|(rect, row, mask)| row.map(|y| (rect, y, mask)))
    }
}

pub(super) type TranscriptPaint<'a> = (ReplayCrops, Paint<'a>);

// Three-bit mask in glass_optics.w, matching LensSourceBand and frost_seed.
// Each band layer is the popcount of enabled lower-order bits.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReplayFrost {
    None = 0, Lower = 1, Topbar = 2, Both = 3,
    Foreground = 4, LowerForeground = 5, TopbarForeground = 6, All = 7,
}

impl ReplayFrost {
    fn for_bands(lower: bool, topbar: bool) -> Self {
        match (lower, topbar) {
            (false, false) => Self::None,
            (true, false) => Self::Lower,
            (false, true) => Self::Topbar,
            (true, true) => Self::Both,
        }
    }

    fn with_foreground(self, foreground: bool) -> Self {
        if !foreground { return self; }
        match self {
            Self::None => Self::Foreground, Self::Lower => Self::LowerForeground,
            Self::Topbar => Self::TopbarForeground, Self::Both => Self::All,
            other => other,
        }
    }

    const fn layers(self) -> u32 { (self as u32).count_ones() }

    pub(super) fn byte_size(self, size: (u32, u32)) -> Option<u64> {
        match self {
            Self::None => Some(0),
            _ => lens::FrostFrame::byte_size(size)?.checked_mul(u64::from(self.layers())),
        }
    }
}

pub(super) struct TranscriptFrame {
    pub(super) crop: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
    pub(super) frost: Option<lens::FrostFrame>,
    pub(super) groups: layered::Groups,
    seeds: [Option<wgpu::BindGroup>; 2],
    paint_inputs: [Option<wgpu::BindGroup>; 2],
    lights: wgpu::Buffer,
    optics: Option<wgpu::BindGroup>,
}

impl TranscriptFrame {
    /// The new lens recipe or lamp table needs a fresh binding. Retain the
    /// crop and Frost allocations; encode still paints and seeds them afresh.
    pub(super) fn invalidate_optics(&mut self) {
        self.optics = None;
        self.groups.clear();
    }

    pub(super) fn optical_binding(&self) -> &wgpu::BindGroup {
        self.optics.as_ref().expect("single-seat replay optics")
    }
}

#[cfg(test)]
#[test]
fn replay_frost_band_count_and_image_charge() {
    let size = (3840, 2160);
    let one = lens::FrostFrame::byte_size(size).unwrap();
    for mask in 0_u32..8 {
        let frost = ReplayFrost::for_bands(mask & 1 != 0, mask & 2 != 0).with_foreground(mask & 4 != 0);
        let layers = mask.count_ones();
        assert_eq!(frost as u32, mask);
        assert_eq!(frost.layers(), layers);
        assert_eq!(frost.byte_size(size), Some(one * u64::from(layers)));
    }
    // Layer charges remain arithmetic metadata; admission follows device limits.
    let size = (4800, 4800);
    assert!(frame_image_bytes(size).is_some());
    assert!(ReplayFrost::Both.byte_size(size).unwrap() > ReplayFrost::Lower.byte_size(size).unwrap());
    assert_eq!(ReplayFrost::Both.byte_size((u32::MAX, u32::MAX)), None);
}

#[cfg(test)]
#[path = "renderer_transcript_sources_tests.rs"]
mod sources_tests;

#[cfg(test)]
impl TranscriptFrame {
    pub(super) fn has_frost(&self) -> bool { self.frost.is_some() }

    pub(super) fn frost_layers(&self) -> u32 { self.frost.as_ref().map_or(0, lens::FrostFrame::layers) }
}

impl Renderer {
    pub(super) fn transcript_needs_frost(&self) -> bool {
        // The request panel keeps a local Frost floor even with global blur at zero.
        self.chat_glass.request_depth.is_some() || self.element_values(3000).background_blur > 0.0
            || (self.glass && self.element_values(0).background_blur > 0.0
                && self.chat_glass.foreground_start() < self.chat_glass.count())
    }

    /// Charge the Lower snapshots, linear source crop and its optional Frost
    /// layer. The lens HDR attachment doubles as the paint target before T.
    pub fn admits_transcript_source(&self, crop_bytes: u64) -> bool {
        self.admits_replay(crop_bytes, 0, None, self.layer_plan().overlap)
    }

    /// Lens writes the selected foreground's visible area in the fractional
    /// guide lane for GPUI span removal. Resolve uses the integer center ID.
    pub const FOREGROUND_TRANSCRIPT_OPTICS: bool = true;

    pub const MAX_LAYOUT_GLASS: usize = chat_glass::MAX_SURFACES;

    /// Called after the host publishes the target popup as the last foreground
    /// patch. A culled suffix entry makes the host's count ambiguous; keep
    /// ordinary drawing instead of binding a different pane's guide ID.
    pub fn foreground_transcript_owner(&self, expected_front_count: usize) -> Option<u32> {
        let count = self.chat_glass.count() - self.chat_glass.foreground_start();
        (count as usize == expected_front_count).then(|| self.last_foreground_id()).flatten()
    }

    fn last_foreground_id(&self) -> Option<u32> {
        let count = self.chat_glass.count();
        (Self::FOREGROUND_TRANSCRIPT_OPTICS && self.oneiron_ui && self.glass
            && self.chat_glass.has_popup_replay_tail()).then(|| 3099 + count)
    }

    pub(super) fn foreground_transcript_sigma(&self) -> f32 {
        // The glass menu uses the same themed global Frost setting as the
        // Composer default, including an explicit global zero. Do not inherit
        // the Composer's instance overrides or change other chat materials.
        let blur = self.element_values(0).background_blur;
        32.0 * blur * blur * self.options.render_scale
    }

    pub(super) fn transcript_needs_owner_frost(&self, foreground_id: u32) -> bool {
        if foreground_id == 0 { return self.transcript_needs_frost(); }
        self.chat_glass.popup_forces_frost() || self.foreground_transcript_sigma() > 0.0
            || (self.oneiron_composer_active() && self.element_values(3000).background_blur > 0.0)
    }

    pub fn admits_foreground_transcript_source(&self, crop_bytes: u64, foreground_id: u32) -> bool {
        foreground_id != 0 && self.admits_replay(crop_bytes, foreground_id, None, self.layer_plan().overlap)
    }

    /// `bytes` charges the host's display atlas; the shared HDR attachment
    /// holds the sidebar's temporary underlay during this seat's paint.
    pub fn admits_sidebar_source(&self, rect: [u32; 4], bytes: u64) -> bool {
        self.sidebar_source_depth(rect, bytes).is_some()
    }

    fn sidebar_source_depth(&self, rect: [u32; 4], bytes: u64) -> Option<f32> {
        let size = self.native_replay_size()?;
        if !self.oneiron_ui || !self.glass || !local_rect(rect, size) { return None; }
        layered::image_bytes(size)?.checked_add(bytes)?;
        let crop = raster_bounds(rect);
        self.chat_glass.sidebar_layers().find(|&(_, bounds)| !disjoint(crop, projected_bounds(bounds, size, 0.0)))
            .map(|(depth, _)| depth)
    }

    fn native_replay_size(&self) -> Option<(u32, u32)> {
        let size = self.optics.as_ref()?.frame.size;
        // Legacy multi-structural joins retain their ordinary GPUI paint.
        (self.dot_matrix.is_some() && self.image_background.is_none()
            && self.ui_material_snapshot.glass.is_none() && self.sidebar_glass.is_none()
            && size == (self.config.width, self.config.height)).then_some(size)
    }

    fn admits_replay(&self, crop_bytes: u64, foreground_id: u32, rect: Option<[u32; 4]>, overlap: bool) -> bool {
        let owns_source = if foreground_id == 0 {
            self.oneiron_composer_active() || (self.oneiron_ui && self.glass && self.chat_glass.request_depth.is_some())
        } else { self.last_foreground_id() == Some(foreground_id) };
        if !owns_source { return false; }
        let Some(size) = self.native_replay_size() else { return false; };
        let frost = if foreground_id == 0 { self.replay_frost_for(true, false, 0) }
            else { ReplayFrost::None.with_foreground(self.transcript_needs_owner_frost(foreground_id)) };
        rect.is_none_or(|rect| local_rect(rect, size))
            && self.admits_replay_bytes(crop_bytes, frost, size, overlap)
    }

    fn admits_replay_bytes(&self, bytes: u64, frost: ReplayFrost, size: (u32, u32), overlap: bool) -> bool {
        let layered = if overlap { layered::image_bytes(size) } else { Some(0) };
        frost.layers() <= self.device.limits().max_texture_array_layers
            && frost.byte_size(size).and_then(|s| s.checked_add(bytes)?.checked_add(layered?)).is_some()
    }

    fn topbar_transcript_frost(&self) -> bool {
        // SOURCE_TOPBAR belongs only to the winning 3003 receiver. Raised
        // content or a same-depth Composer overlap selects a different band.
        self.element_values(3003).background_blur > 0.0
    }

    fn replay_frost_for(&self, lower: bool, topbar: bool, owner: u32) -> ReplayFrost {
        ReplayFrost::for_bands(lower && self.transcript_needs_owner_frost(owner),
            topbar && self.topbar_transcript_frost())
    }

    pub(super) fn replay_frost(&self, crops: ReplayCrops, owner: u32) -> ReplayFrost {
        self.replay_frost_for(crops.lower[2] != 0, crops.topbar[2] != 0, 0)
            .with_foreground(crops.foreground[2] != 0 && self.transcript_needs_owner_frost(owner))
    }

    /// Recheck exact native rects, the shared crop atlas footprint and the
    /// Frost layer for each blurred band. Keep the admitted Lower on rejection.
    pub fn admits_topbar_transcript_source(&self, topbar: [u32; 4], lower: Option<([u32; 4], u32)>) -> bool {
        self.admits_bar(topbar, lower, self.layer_plan().overlap)
    }

    fn admits_bar(&self, topbar: [u32; 4], lower: Option<([u32; 4], u32)>, overlap: bool) -> bool {
        let Some(size) = self.native_replay_size() else { return false; };
        let Some(bar) = self.topbar_glass.filter(|_| self.oneiron_ui && self.element_values(3003).glass) else { return false; };
        let Some(bounds) = surface_bounds(bar) else { return false; };
        let crop = raster_bounds(topbar);
        let [l, t, r, b] = projected_bounds(bounds, size, 2.0);
        // Root includes a bounded strip of body immediately below the glass
        // as refraction/Frost donors. It earns no sharp-removal coverage.
        let donor = 16.0 * f64::from(size.1) / f64::from(bar.viewport_height);
        if !local_rect(topbar, size) || crop[0] < l || crop[1] < t || crop[2] > r || crop[3] > b + donor
            || disjoint(crop, projected_bounds(bounds, size, 0.0)) { return false; }
        if let Some((rect, owner)) = lower {
            let Some(bytes) = local_bytes([rect[2], rect[3]]) else { return false; };
            if !self.admits_replay(bytes, owner, Some(rect), overlap) { return false; }
        }
        let crops = ReplayCrops {
            lower: lower.filter(|(_, owner)| *owner == 0).map_or([0; 4], |(rect, _)| rect), topbar,
            foreground: lower.filter(|(_, owner)| *owner != 0).map_or([0; 4], |(rect, _)| rect),
        };
        let Some(atlas) = crops.atlas() else { return false; };
        let atlas = atlas.drawer_capacity(size.1);
        let [w, h] = atlas.size;
        let frost = self.replay_frost(crops, lower.map_or(0, |(_, owner)| owner));
        w <= self.device.limits().max_texture_dimension_2d && h <= self.device.limits().max_texture_dimension_2d
            && self.admits_replay_bytes(atlas.bytes, frost, size, overlap)
    }

    /// Same render transaction as render_into. The caller replays only the current
    /// transcript paint span, using Load and this physical scissor, on the original queue.
    pub fn render_into_with_transcript(&mut self, moving: bool,
        forced_colors: bool, target: &wgpu::Texture, view: &wgpu::TextureView,
        rect: [u32; 4],
        paint: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView) -> Result<(), String>,
    ) -> Result<(), String> {
        self.render_into_with_glass_replay(moving, forced_colors, target, view, rect, 0, paint)
    }

    pub fn render_into_with_glass_replay(&mut self, moving: bool,
        forced_colors: bool, target: &wgpu::Texture, view: &wgpu::TextureView,
        rect: [u32; 4], foreground_id: u32,
        paint: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView) -> Result<(), String>,
    ) -> Result<(), String> {
        self.render_into_with_local_replays(moving, forced_colors, target, view,
            Some((rect, foreground_id)), None, paint)
    }

    /// Legacy combined callback, invoked exactly once. A nonzero owner maps
    /// the historical Lower argument into the independent Popup atlas slot.
    pub fn render_into_with_local_replays(&mut self, moving: bool,
        forced_colors: bool, target: &wgpu::Texture, view: &wgpu::TextureView,
        lower: Option<([u32; 4], u32)>, topbar: Option<[u32; 4]>,
        paint: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView) -> Result<(), String>,
    ) -> Result<(), String> {
        let composer = lower.filter(|(_, owner)| *owner == 0).map(|(rect, _)| rect);
        let foreground = lower.filter(|(_, owner)| *owner != 0);
        self.glass_frame().render_glass_sources(moving, forced_colors, target, view,
            composer, topbar, foreground, None, Replay::Legacy(Some(Box::new(paint))))
    }

    /// Replay each source independently at native viewport coordinates. The
    /// source mask is Composer=1, Topbar=2 or Popup=4. Final display resolve stays shared.
    pub fn render_into_with_glass_sources(&mut self, moving: bool,
        forced_colors: bool, target: &wgpu::Texture, view: &wgpu::TextureView,
        lower: Option<[u32; 4]>, topbar: Option<[u32; 4]>, foreground: Option<([u32; 4], u32)>,
        paint: impl FnMut(&mut wgpu::CommandEncoder, &wgpu::TextureView, u32) -> Result<(), String>,
    ) -> Result<(), String> {
        self.render_into_with_sidebar_source(moving, forced_colors, target, view,
            lower, topbar, foreground, None, paint)
    }

    /// As above, with an independent sidebar paint (8) on the composed linear
    /// underlay. Use Load and the supplied physical scissor for each source.
    pub fn render_into_with_sidebar_source(&mut self, moving: bool,
        forced_colors: bool, target: &wgpu::Texture, view: &wgpu::TextureView,
        lower: Option<[u32; 4]>, topbar: Option<[u32; 4]>, foreground: Option<([u32; 4], u32)>,
        sidebar: Option<[u32; 4]>,
        paint: impl FnMut(&mut wgpu::CommandEncoder, &wgpu::TextureView, u32) -> Result<(), String>,
    ) -> Result<(), String> {
        self.glass_frame().render_into_with_sidebar_source(moving, forced_colors, target, view,
            lower, topbar, foreground, sidebar, paint)
    }

    /// Exact source admission shares the physical frame and budget gates.
    /// Composer/Popup scissors may overlap: independent paint/copy isolates them.
    pub fn admits_glass_sources(&self, lower: Option<[u32; 4]>, topbar: Option<[u32; 4]>,
        foreground: Option<([u32; 4], u32)>) -> bool {
        self.admits_sources(lower, topbar, foreground, self.layer_plan().overlap)
    }

    fn admits_sources(&self, lower: Option<[u32; 4]>, topbar: Option<[u32; 4]>,
        foreground: Option<([u32; 4], u32)>, overlap: bool) -> bool {
        let Some(size) = self.native_replay_size() else { return false; };
        for (rect, owner) in lower.map(|rect| (rect, 0)).into_iter().chain(foreground) {
            let Some(bytes) = local_bytes([rect[2], rect[3]]) else { return false; };
            if !self.admits_replay(bytes, owner, Some(rect), overlap) { return false; }
        }
        if foreground.is_some_and(|(_, owner)| owner == 0) { return false; }
        if let Some(bar) = topbar {
            if !self.admits_bar(bar, lower.map(|rect| (rect, 0)), overlap) {
                return false;
            }
        }
        let crops = ReplayCrops { lower: lower.unwrap_or([0; 4]), topbar: topbar.unwrap_or([0; 4]),
            foreground: foreground.map_or([0; 4], |(rect, _)| rect) };
        let Some(atlas) = crops.atlas() else { return false; };
        let atlas = atlas.drawer_capacity(size.1);
        let frost = self.replay_frost(crops, foreground.map_or(0, |(_, id)| id));
        atlas.size.into_iter().all(|v| v <= self.device.limits().max_texture_dimension_2d)
            && self.admits_replay_bytes(atlas.bytes, frost, size, overlap)
            && (!overlap || Self::composited_source_temporary_bytes(crops.foreground)
                .and_then(|popup| atlas.bytes.checked_add(popup)?.checked_add(layered::image_bytes(size)?)?
                    .checked_add(frost.byte_size(size)?)).is_some())
    }
}

impl GlassFrame<'_> {
    pub fn admits_transcript_source(&self, bytes: u64) -> bool {
        self.admits_replay(bytes, 0, None, self.plan.overlap)
    }

    pub fn admits_glass_sources(&self, lower: Option<[u32; 4]>, topbar: Option<[u32; 4]>,
        foreground: Option<([u32; 4], u32)>) -> bool {
        self.admits_sources(lower, topbar, foreground, self.plan.overlap)
    }

    /// As above, with an independent sidebar paint (8) on the composed linear
    /// underlay. Use Load and the supplied physical scissor for each source.
    pub fn render_into_with_sidebar_source(&mut self, moving: bool,
        forced_colors: bool, target: &wgpu::Texture, view: &wgpu::TextureView,
        lower: Option<[u32; 4]>, topbar: Option<[u32; 4]>, foreground: Option<([u32; 4], u32)>,
        sidebar: Option<[u32; 4]>,
        paint: impl FnMut(&mut wgpu::CommandEncoder, &wgpu::TextureView, u32) -> Result<(), String>,
    ) -> Result<(), String> {
        self.render_glass_sources(moving, forced_colors, target, view,
            lower, topbar, foreground, sidebar, Replay::Independent(Box::new(paint)))
    }

    fn render_glass_sources(&mut self, moving: bool,
        forced_colors: bool, target: &wgpu::Texture, view: &wgpu::TextureView,
        lower: Option<[u32; 4]>, topbar: Option<[u32; 4]>, foreground: Option<([u32; 4], u32)>,
        sidebar: Option<[u32; 4]>, replay: Replay<'_>,
    ) -> Result<(), String> {
        let sidebar_only = sidebar.is_some() && lower.is_none() && topbar.is_none() && foreground.is_none();
        if forced_colors || (!sidebar_only && !self.admits_glass_sources(lower, topbar, foreground))
            || (target.width(), target.height()) != (self.config.width, self.config.height) {
            return Err("paint source outside the admitted native Oneiron frame".into());
        }
        let crops = ReplayCrops { lower: lower.unwrap_or([0; 4]), topbar: topbar.unwrap_or([0; 4]),
            foreground: foreground.map_or([0; 4], |(rect, _)| rect) };
        let foreground_id = foreground.map_or(0, |(_, id)| id);
        let request_depth = lower.and(self.chat_glass.request_depth);
        let sidebar = match sidebar {
            Some(rect) => Some((rect, self.sidebar_source_depth(rect, 0)
                .ok_or("sidebar source outside the admitted native Oneiron frame")?)),
            None => None,
        };
        self.renderer.render_target(moving, false, view,
            Some((crops, Paint { foreground_id, request_depth, sidebar, replay })), &self.plan)
    }
}

impl Renderer {

    pub fn had_transcript_source(&self) -> bool {
        self.optics.as_ref().is_some_and(|o| o.frame.replay_active)
    }

    /// The same accepted outputs that were just resolved, for suppressing only
    /// the covered part of the subsequent ordinary GPUI transcript draw.
    pub fn transcript_planes(&self) -> Option<(wgpu::TextureView, wgpu::TextureView, wgpu::TextureView)> {
        let frame = &self.optics.as_ref()?.frame;
        (frame.lens_valid && frame.replay_active).then(||
            (frame.hdr_view.clone(), frame.guide_view.clone(), frame.reflected_view.clone()))
    }
}

fn at(texture: &wgpu::Texture, origin: wgpu::Origin3d) -> wgpu::TexelCopyTextureInfo<'_> {
    wgpu::TexelCopyTextureInfo { origin, ..texture.as_image_copy() }
}

pub(super) fn copy_rect(encoder: &mut wgpu::CommandEncoder, from: &wgpu::Texture, to: &wgpu::Texture,
    [x, y, width, height]: [u32; 4]) {
    let origin = wgpu::Origin3d { x, y, z: 0 };
    encoder.copy_texture_to_texture(at(from, origin), at(to, origin),
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 });
}

impl Optics {
    /// Wall and each replay Frost layer have the same physical phase. Changing
    /// the crop origin changes coordinates in the frame uniform, not the mip grid.
    pub(super) fn encode_transcript(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder,
        crops: ReplayCrops, frost: ReplayFrost, Paint { replay, .. }: Paint<'_>, gpu_frame: Option<&mut GpuFrame>,
    ) -> Result<(), String> {
        let mut replay = replay;
        self.encode_transcript_phase(device, encoder, crops, frost, &mut replay, 7, None, gpu_frame)
    }

    pub(super) fn encode_transcript_phase(&mut self, device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder, crops: ReplayCrops, frost: ReplayFrost,
        replay: &mut Replay<'_>, bands: u32, target: Option<layered::Target>, gpu_frame: Option<&mut GpuFrame>,
    ) -> Result<(), String> {
        let frame = &mut self.frame;
        let layers = frost.layers();
        // Reuse the *next* output as paint scratch. The completed underlay
        // remains intact for every overlapping band and the optical dispatch.
        let (source_input, background, hdr) = if let Some(target) = target {
            let layer = frame.layered.as_ref().unwrap();
            let background = if target.first { &frame.background_view } else { &layer.colors[1 - target.color] };
            if bands & SOURCE_FOREGROUND != 0 && target.guide == 0 {
                // Hosts capture the stable public guide before encoding. Only
                // this scissor can retire earlier ink in the Popup callback.
                copy_rect(encoder, layer.guides[1].texture(), &frame.guide, crops.foreground);
            }
            (&layer.replay_input, background, &layer.colors[target.color])
        } else {
            (&self.lens_input_uniform, &frame.background_view, &frame.hdr_view)
        };
        let atlas = crops.atlas().ok_or("invalid admitted replay atlas")?.drawer_capacity(frame.size.1);
        let [width, height] = atlas.size;
        let size = (width, height);
        let wallpaper = &frame.background_view;
        if frame.transcript.as_ref().is_none_or(|s| (s.optics.is_none() && s.groups.is_empty())
            || (s.crop.width(), s.crop.height()) != size || s.lights != self.ui_lights_buffer
            || s.frost.as_ref().map_or(0, lens::FrostFrame::layers) != layers) {
            let old = frame.transcript.take();
            let (crop, reuse) = match old {
                Some(s) if (s.crop.width(), s.crop.height()) == size => (s.crop, s.frost),
                s => (frame_texture(device, "wallpaper and transcript crop", size, BACKGROUND_FORMAT,
                    wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING
                        | if cfg!(test) { wgpu::TextureUsages::COPY_SRC } else { wgpu::TextureUsages::empty() }), s.and_then(|s| s.frost)),
            };
            let source = crop.create_view(&Default::default());
            let p = &self.pipelines.frost;
            let frost = match reuse.filter(|frost| frost.layers() == layers) {
                _ if layers == 0 => None,
                Some(mut frost) => {
                    frost.source = frost.source_group_with_replay(device, p, &self.uniform, source_input, wallpaper, &source);
                    Some(frost)
                }
                _ => Some(lens::FrostFrame::new_with_replay(device, p, frame.size, &self.uniform, source_input, wallpaper, &source, layers)),
            };
            let optics = target.is_none().then(|| self.pipelines.lens.optical_group_with_composer(
                device, &self.uniform, &self.buffers, wallpaper, hdr, &frame.reflected_view, &frame.guide_view,
                &self.lens_input_uniform, &self.ui_material_buffer, &self.ui_lights_buffer, &self.ui_style_buffer,
                &frame.frost, &source, frost.as_ref().unwrap_or(&frame.frost)));
            frame.transcript = Some(TranscriptFrame { crop, view: source, frost, lights: self.ui_lights_buffer.clone(),
                optics, groups: Vec::new(), seeds: [None, None], paint_inputs: [None, None] });
        }
        let source = frame.transcript.as_mut().unwrap();
        let opaque = &self.pipelines.lens.opaque_source;
        let paint_input = target.filter(|t| !t.first).map(|t| {
            source.paint_inputs[t.color].get_or_insert_with(|| device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("composed paint underlay"), layout: &opaque.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(background) }],
            }))
        });
        let initialize = |encoder: &mut wgpu::CommandEncoder, rect @ [x, y, width, height]: [u32; 4]| {
            let Some(group) = paint_input.as_deref() else {
                // Admitted wallpaper rasters already have opaque alpha.
                return copy_rect(encoder, background.texture(), hdr.texture(), rect);
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("opaque composed source"), color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: hdr, resolve_target: None, depth_slice: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })], ..Default::default()
            });
            pass.set_pipeline(opaque);
            pass.set_bind_group(0, group, &[]);
            pass.set_scissor_rect(x, y, width, height);
            pass.draw(0..3, 0..1);
        };
        let copy = |encoder: &mut wgpu::CommandEncoder, [x, y, width, height]: [u32; 4], atlas_y: u32| {
            encoder.copy_texture_to_texture(at(hdr.texture(), wgpu::Origin3d { x, y, z: 0 }),
                at(&source.crop, wgpu::Origin3d { x: 0, y: atlas_y, z: 0 }),
                wgpu::Extent3d { width, height, depth_or_array_layers: 1 });
        };
        match replay {
            Replay::Legacy(paint) => {
                if let Some(paint) = paint.take() {
                    for (rect, _, _) in crops.copies(atlas) { initialize(encoder, rect); }
                    paint(encoder, hdr)?;
                    for (rect, row, _) in crops.copies(atlas) { copy(encoder, rect, row); }
                }
            }
            Replay::Independent(paint) => {
                for (rect, row, mask) in crops.copies(atlas).filter(|(_, _, mask)| mask & bands != 0) {
                    initialize(encoder, rect);
                    paint(encoder, hdr, mask)?;
                    copy(encoder, rect, row);
                }
            }
        }
        if let Some(frost) = &source.frost {
            let seed = if let Some(target) = target && !target.first {
                source.seeds[target.color].get_or_insert_with(|| frost.source_group_with_replay(
                    device, &self.pipelines.frost, &self.uniform, source_input, background, &source.view))
            } else { &frost.source };
            frost.encode_from(encoder, &self.pipelines.frost, seed,
                gpu_frame.map(|frame| frame.compute_writes(Stage::TranscriptFrost)));
        }
        Ok(())
    }
}
