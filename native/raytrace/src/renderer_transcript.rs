//! Same-frame source for the existing through-path. No display feedback, new
//! glass, or second optical dispatch. Only the source rectangle is copied.
use super::*;
use crate::gpu_timings::{GpuFrame, Stage};
use pion_ui::replay_atlas::{ReplayAtlas, fits_local_budget, local_bytes};

type Replay<'a> = Box<dyn FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView) -> Result<(), String> + 'a>;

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
    w != 0 && h != 0 && (w, h) != size && x.checked_add(w).is_some_and(|v| v <= size.0)
        && y.checked_add(h).is_some_and(|v| v <= size.1)
}

fn surface_bounds(s: crate::glass_surface::GlassSurface) -> Option<[f32; 4]> {
    let ([x, y], [w, h], _) = s.world_geometry().ok()?;
    Some([x - w, y - h, x + w, y + h])
}

pub(super) struct Paint<'a> {
    // 0 means Composer 3000. Otherwise this is an accepted chat guide ID.
    pub(super) foreground_id: u32,
    replay: Replay<'a>,
}
#[derive(Clone, Copy, Default)]
pub(super) struct ReplayCrops {
    pub(super) lower: [u32; 4],
    pub(super) topbar: [u32; 4],
}

impl ReplayCrops {
    fn atlas(self) -> Option<ReplayAtlas> {
        let size = |rect: [u32; 4]| (rect != [0; 4]).then_some([rect[2], rect[3]]);
        ReplayAtlas::new(size(self.lower), size(self.topbar))
    }

    fn copies(self, atlas: ReplayAtlas) -> impl Iterator<Item = ([u32; 4], u32)> {
        [(self.lower, atlas.lower_y), (self.topbar, atlas.topbar_y)]
            .into_iter().filter_map(|(rect, row)| row.map(|y| (rect, y)))
    }
}

pub(super) type TranscriptPaint<'a> = (ReplayCrops, Paint<'a>);

// Bit mask in glass_optics.w. Lower and Topbar match LensSourceBand and
// frost_seed. A lone band occupies layer 0; if both need Frost, Topbar is at 1.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReplayFrost { None = 0, Lower = 1, Topbar = 2, Both = 3 }

impl ReplayFrost {
    fn for_bands(lower: bool, topbar: bool) -> Self {
        match (lower, topbar) {
            (false, false) => Self::None,
            (true, false) => Self::Lower,
            (false, true) => Self::Topbar,
            (true, true) => Self::Both,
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
    crop: wgpu::Texture,
    frost: Option<lens::FrostFrame>,
    lights: wgpu::Buffer,
    optics: Option<wgpu::BindGroup>,
}

impl TranscriptFrame {
    /// The new lens recipe or lamp table needs a fresh binding. Retain the
    /// crop and Frost allocations; encode still paints and seeds them afresh.
    pub(super) fn invalidate_optics(&mut self) {
        self.optics = None;
    }

    pub(super) fn optical_binding(&self) -> &wgpu::BindGroup {
        self.optics.as_ref().expect("encoded replay optics")
    }
}

#[cfg(test)]
#[test]
fn replay_frost_band_count_and_image_charge() {
    let size = (3840, 2160);
    let one = lens::FrostFrame::byte_size(size).unwrap();
    for (lower, bar, mask, layers) in [(false, false, 0, 0), (true, false, 1, 1),
        (false, true, 2, 1), (true, true, 3, 2)] {
        let frost = ReplayFrost::for_bands(lower, bar);
        assert_eq!(frost as u32, mask);
        assert_eq!(frost.layers(), layers);
        assert_eq!(frost.byte_size(size), Some(one * u64::from(layers)));
    }
    // Near the unchanged budget, adding exactly one layer can reject Topbar
    // while keeping a valid Lower. The three crop images still use 16 B/px.
    let size = (4800, 4800);
    let base = frame_image_bytes(size).unwrap();
    let fits = |frost: ReplayFrost| base + frost.byte_size(size).unwrap()
        + pion_ui::replay_atlas::MAX_LOCAL_BYTES <= FRAME_IMAGE_BUDGET;
    assert!(fits(ReplayFrost::Lower));
    assert!(!fits(ReplayFrost::Both));
    assert_eq!(ReplayFrost::Both.byte_size((u32::MAX, u32::MAX)), None);
}

#[cfg(test)]
impl TranscriptFrame {
    pub(super) fn has_frost(&self) -> bool { self.frost.is_some() }

    pub(super) fn frost_layers(&self) -> u32 { self.frost.as_ref().map_or(0, lens::FrostFrame::layers) }
}

impl Renderer {
    pub(super) fn transcript_needs_frost(&self) -> bool {
        // Other structural panes are excluded from the replay crop. A
        // retained Raised slab can add variance above the Composer.
        self.element_values(3000).background_blur > 0.0 || (self.glass && self.background_blur > 0.0
            && self.chat_glass.foreground_start() < self.chat_glass.count())
    }

    /// Charge the Lower snapshots, linear source crop and its optional Frost
    /// layer. The lens HDR attachment doubles as the paint target before T.
    pub fn admits_transcript_source(&self, crop_bytes: u64) -> bool {
        self.admits_replay(crop_bytes, 0, None)
    }

    /// Lens writes the selected foreground's visible area in the fractional
    /// guide lane for GPUI span removal. Resolve uses the integer center ID.
    pub const FOREGROUND_TRANSCRIPT_OPTICS: bool = true;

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
        self.foreground_transcript_sigma() > 0.0
            || (self.oneiron_composer_active() && self.element_values(3000).background_blur > 0.0)
    }

    pub fn admits_foreground_transcript_source(&self, crop_bytes: u64, foreground_id: u32) -> bool {
        foreground_id != 0 && self.admits_replay(crop_bytes, foreground_id, None)
    }

    fn replay_clear_of_topbar(&self, foreground_id: u32, rect: Option<[u32; 4]>, size: (u32, u32)) -> bool {
        let Some(topbar) = self.topbar_glass else { return true; };
        let Some(bar) = surface_bounds(topbar) else { return false; };
        // One pixel for the receiver footprint and layout/projection roundoff.
        let bar = projected_bounds(bar, size, 1.0);
        let source = if let Some(rect) = rect {
            raster_bounds(rect)
        } else {
            // GPUI preflight exposes only the byte count. Its crop uses the
            // measured Composer or selected (post-cull) clipped popup, snapped
            // outward at native scale. Leave room for that snap and f32 phase.
            let bounds = if foreground_id == 0 {
                self.glass_surface.and_then(surface_bounds)
            } else {
                self.chat_glass.patch_rects().last().flatten()
            };
            let Some(bounds) = bounds else { return false; };
            projected_bounds(bounds, size, 2.0)
        };
        disjoint(bar, source)
    }

    fn native_replay_size(&self) -> Option<(u32, u32)> {
        let size = self.optics.as_ref()?.frame.size;
        // Legacy multi-structural joins retain their ordinary GPUI paint.
        (self.dot_matrix.is_some() && self.image_background.is_none()
            && self.ui_material_snapshot.glass.is_none() && self.sidebar_glass.is_none()
            && size == (self.config.width, self.config.height)).then_some(size)
    }

    fn admits_replay(&self, crop_bytes: u64, foreground_id: u32, rect: Option<[u32; 4]>) -> bool {
        let owns_source = if foreground_id == 0 { self.oneiron_composer_active() }
            else { self.last_foreground_id() == Some(foreground_id) };
        if !owns_source { return false; }
        let Some(size) = self.native_replay_size() else { return false; };
        let frost = self.replay_frost_for(true, false, foreground_id);
        self.replay_clear_of_topbar(foreground_id, None, size)
            && rect.is_none_or(|rect| local_rect(rect, size) && self.replay_clear_of_topbar(foreground_id, Some(rect), size))
            && self.admits_replay_bytes(crop_bytes, frost, size)
    }

    fn admits_replay_bytes(&self, bytes: u64, frost: ReplayFrost, size: (u32, u32)) -> bool {
        fits_local_budget(bytes)
            && frost.layers() <= self.device.limits().max_texture_array_layers
            && frost.byte_size(size).and_then(|s| s.checked_add(bytes))
                .is_some_and(|b| self.admits_host_frame_image(b))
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
        self.replay_frost_for(crops.lower[2] != 0, crops.topbar[2] != 0, owner)
    }

    /// Recheck exact native rects, the shared crop atlas footprint and the
    /// Frost layer for each blurred band. Keep the admitted Lower on rejection.
    pub fn admits_topbar_transcript_source(&self, topbar: [u32; 4], lower: Option<([u32; 4], u32)>) -> bool {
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
            if !disjoint(crop, raster_bounds(rect)) || !self.admits_replay(bytes, owner, Some(rect)) { return false; }
        }
        let crops = ReplayCrops { lower: lower.map_or([0; 4], |(rect, _)| rect), topbar };
        let Some(atlas) = crops.atlas() else { return false; };
        let [w, h] = atlas.size;
        let frost = self.replay_frost(crops, lower.map_or(0, |(_, owner)| owner));
        w <= size.0 && h <= size.1 && (w, h) != size
            && self.admits_replay_bytes(atlas.bytes, frost, size)
    }

    /// Same render transaction as render_into. The caller replays only the current
    /// transcript paint span, using Load and this physical scissor, on the original queue.
    pub fn render_into_with_transcript(&mut self, moving: bool, panel: &crate::panel::PanelDraw,
        scale: f32, forced_colors: bool, target: &wgpu::Texture, view: &wgpu::TextureView,
        rect: [u32; 4],
        paint: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView) -> Result<(), String>,
    ) -> Result<(), String> {
        self.render_into_with_glass_replay(moving, panel, scale, forced_colors, target, view, rect, 0, paint)
    }

    pub fn render_into_with_glass_replay(&mut self, moving: bool, panel: &crate::panel::PanelDraw,
        scale: f32, forced_colors: bool, target: &wgpu::Texture, view: &wgpu::TextureView,
        rect: [u32; 4], foreground_id: u32,
        paint: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView) -> Result<(), String>,
    ) -> Result<(), String> {
        self.render_into_with_local_replays(moving, panel, scale, forced_colors, target, view,
            Some((rect, foreground_id)), None, paint)
    }

    /// One replay callback at native viewport coordinates; only the certified
    /// scissors enter the atlas. Lower remains the legacy Composer/popup slot.
    pub fn render_into_with_local_replays(&mut self, moving: bool, panel: &crate::panel::PanelDraw,
        scale: f32, forced_colors: bool, target: &wgpu::Texture, view: &wgpu::TextureView,
        lower: Option<([u32; 4], u32)>, topbar: Option<[u32; 4]>,
        paint: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView) -> Result<(), String>,
    ) -> Result<(), String> {
        let ready = if let Some(topbar) = topbar { self.admits_topbar_transcript_source(topbar, lower) }
            else { lower.is_some_and(|(r, owner)| local_bytes([r[2], r[3]])
                .is_some_and(|b| self.admits_replay(b, owner, Some(r)))) };
        if forced_colors || !ready || (target.width(), target.height()) != (self.config.width, self.config.height) {
            return Err("paint source outside the admitted native Oneiron frame".into());
        }
        let (lower, foreground_id) = lower.unwrap_or(([0; 4], 0));
        let crops = ReplayCrops { lower, topbar: topbar.unwrap_or([0; 4]) };
        self.render_target(moving, panel, scale, false, target, view, None, None,
            Some((crops, Paint { foreground_id, replay: Box::new(paint) })))
    }

    pub fn had_transcript_source(&self) -> bool {
        self.optics.as_ref().is_some_and(|o| o.frame.transcript.is_some())
    }

    /// The same accepted outputs that were just resolved, for suppressing only
    /// the covered part of the subsequent ordinary GPUI transcript draw.
    pub fn transcript_planes(&self) -> Option<(wgpu::TextureView, wgpu::TextureView, wgpu::TextureView)> {
        let frame = &self.optics.as_ref()?.frame;
        (frame.lens_valid && frame.transcript.is_some()).then(||
            (frame.hdr_view.clone(), frame.guide_view.clone(), frame.reflected_view.clone()))
    }
}

impl Optics {
    /// Wall and each replay Frost layer have the same physical phase. Changing
    /// the crop origin changes coordinates in the frame uniform, not the mip grid.
    pub(super) fn encode_transcript(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder,
        crops: ReplayCrops, frost: ReplayFrost, Paint { replay, .. }: Paint<'_>, gpu_frame: Option<&mut GpuFrame>,
    ) -> Result<(), String> {
        let layers = frost.layers();
        let frame = &mut self.frame;
        let hdr = &frame.hdr_view;
        let atlas = crops.atlas().ok_or("invalid admitted replay atlas")?;
        let [width, height] = atlas.size;
        let size = (width, height);
        let wallpaper = &frame.background_view;
        if frame.transcript.as_ref().is_none_or(|s| s.optics.is_none()
            || (s.crop.width(), s.crop.height()) != size || s.lights != self.ui_lights_buffer
            || s.frost.as_ref().map_or(0, lens::FrostFrame::layers) != layers) {
            let old = frame.transcript.take();
            let (crop, reuse) = match old {
                Some(s) if (s.crop.width(), s.crop.height()) == size => (s.crop, s.frost),
                s => (frame_texture(device, "wallpaper and transcript crop", size, BACKGROUND_FORMAT,
                    wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING), s.and_then(|s| s.frost)),
            };
            let source = crop.create_view(&Default::default());
            let p = &self.pipelines.frost;
            let frost = match reuse.filter(|frost| frost.layers() == layers) {
                _ if layers == 0 => None,
                Some(mut frost) => {
                    frost.source = frost.source_group_with_replay(device, p, &self.uniform, &self.lens_input_uniform, wallpaper, &source);
                    Some(frost)
                }
                _ => Some(lens::FrostFrame::new_with_replay(device, p, frame.size, &self.uniform, &self.lens_input_uniform, wallpaper, &source, layers)),
            };
            let group = self.pipelines.lens.optical_group_with_composer(device, &self.uniform, &self.buffers,
                wallpaper, hdr, &frame.reflected_view, &frame.guide_view,
                &self.lens_input_uniform, &self.ui_material_buffer, &self.ui_lights_buffer, &self.ui_style_buffer,
                &frame.frost, &source, frost.as_ref().unwrap_or(&frame.frost));
            frame.transcript = Some(TranscriptFrame { crop, frost, lights: self.ui_lights_buffer.clone(), optics: Some(group) });
        }
        let source = frame.transcript.as_ref().unwrap();
        fn at(texture: &wgpu::Texture, origin: wgpu::Origin3d) -> wgpu::TexelCopyTextureInfo<'_> {
            wgpu::TexelCopyTextureInfo { origin, ..texture.as_image_copy() }
        }
        for ([x, y, width, height], _) in crops.copies(atlas) {
            let origin = wgpu::Origin3d { x, y, z: 0 };
            let extent = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
            encoder.copy_texture_to_texture(at(&frame.background_texture, origin), at(&frame.hdr, origin), extent);
        }
        replay(encoder, hdr)?;
        for ([x, y, width, height], atlas_y) in crops.copies(atlas) {
            encoder.copy_texture_to_texture(at(&frame.hdr, wgpu::Origin3d { x, y, z: 0 }),
                at(&source.crop, wgpu::Origin3d { x: 0, y: atlas_y, z: 0 }),
                wgpu::Extent3d { width, height, depth_or_array_layers: 1 });
        }
        if let Some(frost) = &source.frost {
            frost.encode(encoder, &self.pipelines.frost,
                gpu_frame.map(|frame| frame.compute_writes(Stage::TranscriptFrost)));
        }
        Ok(())
    }
}
