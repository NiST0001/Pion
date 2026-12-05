//! Same-frame source for the existing through-path. No display feedback, new
//! glass, or second optical dispatch. Only the source rectangle is copied.
use super::*;
use crate::gpu_timings::{GpuFrame, Stage};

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

fn surface_bounds(s: crate::glass_surface::GlassSurface) -> Option<[f32; 4]> {
    let ([x, y], [w, h], _) = s.world_geometry().ok()?;
    Some([x - w, y - h, x + w, y + h])
}

pub(super) struct Paint<'a> {
    // 0 means Composer 3000. Otherwise this is an accepted chat guide ID.
    pub(super) foreground_id: u32,
    replay: Replay<'a>,
}
pub(super) type TranscriptPaint<'a> = ([u32; 4], Paint<'a>);

pub(super) struct TranscriptFrame {
    crop: wgpu::Texture,
    frost: Option<lens::FrostFrame>,
    lights: wgpu::Buffer,
    cache: Option<wgpu::Buffer>,
    pub(super) optics: wgpu::BindGroup,
}

#[cfg(test)]
impl TranscriptFrame {
    pub(super) fn has_frost(&self) -> bool { self.frost.is_some() }
}

impl Renderer {
    pub(super) fn transcript_needs_frost(&self) -> bool {
        // Other structural panes are excluded from the replay crop. A
        // retained Raised slab can add variance above the Composer.
        self.element_values(3000).background_blur > 0.0 || (self.glass && self.background_blur > 0.0
            && self.chat_glass.foreground_start() < self.chat_glass.count())
    }

    /// Charge the host snapshots, linear source crop, and one additional exact Frost
    /// pyramid. No full-size source image: the lens HDR attachment is free before T.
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
        let source = if let Some([x, y, w, h]) = rect {
            [f64::from(x), f64::from(y), f64::from(x) + f64::from(w), f64::from(y) + f64::from(h)]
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

    fn admits_replay(&self, crop_bytes: u64, foreground_id: u32, rect: Option<[u32; 4]>) -> bool {
        let owns_source = if foreground_id == 0 { self.oneiron_composer_active() }
            else { self.last_foreground_id() == Some(foreground_id) };
        if !owns_source { return false; }
        let Some(optics) = &self.optics else { return false; };
        let size = optics.frame.size;
        let pyramid = if self.transcript_needs_owner_frost(foreground_id) { lens::FrostFrame::byte_size(size) } else { Some(0) };
        self.dot_matrix.is_some() && self.image_background.is_none()
            // Legacy multi-structural joins retain their ordinary GPUI paint.
            && self.ui_material_snapshot.glass.is_none() && self.sidebar_glass.is_none()
            && size == (self.config.width, self.config.height)
            && self.replay_clear_of_topbar(foreground_id, None, size)
            && rect.is_none_or(|rect| self.replay_clear_of_topbar(foreground_id, Some(rect), size))
            && crop_bytes != 0 && crop_bytes <= 16 * 1024 * 1024
            && pyramid.and_then(|s| s.checked_add(crop_bytes))
                .is_some_and(|bytes| self.admits_host_frame_image(bytes))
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
        rect @ [x, y, w, h]: [u32; 4], foreground_id: u32,
        paint: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView) -> Result<(), String>,
    ) -> Result<(), String> {
        let size = (target.width(), target.height());
        let bytes = (u64::from(w) * u64::from(h)).checked_mul(16);
        if forced_colors || w == 0 || h == 0 || (w, h) == size || size != (self.config.width, self.config.height)
            || x.checked_add(w).is_none_or(|v| v > size.0) || y.checked_add(h).is_none_or(|v| v > size.1)
            || !bytes.is_some_and(|b| self.admits_replay(b, foreground_id, Some(rect))) {
            return Err("paint source outside the admitted native Oneiron frame".into());
        }
        self.render_target(moving, panel, scale, false, target, view, None, None,
            Some((rect, Paint { foreground_id, replay: Box::new(paint) })))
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
    /// Dimensions/physical phase of both Frost inputs match exactly. Changing
    /// the crop origin changes coordinates in the frame uniform, not the mip grid.
    pub(super) fn encode_transcript(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder,
        [x, y, w, h]: [u32; 4], needs_frost: bool, Paint { replay, .. }: Paint<'_>, gpu_frame: Option<&mut GpuFrame>,
    ) -> Result<(), String> {
        let frame = &mut self.frame;
        let hdr = &frame.hdr_view;
        let size = (w, h);
        let extent = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        let origin = wgpu::Origin3d { x, y, z: 0 };
        let wallpaper = &frame.background_view;
        let cache = frame.lamps.buffer();
        if frame.transcript.as_ref().is_none_or(|s| (s.crop.width(), s.crop.height()) != size || s.lights != self.ui_lights_buffer
            || s.cache.as_ref() != cache || s.frost.is_some() != needs_frost) {
            let old = frame.transcript.take();
            let (crop, reuse) = match old {
                Some(s) if (s.crop.width(), s.crop.height()) == size => (s.crop, s.frost),
                s => (frame_texture(device, "wallpaper and transcript crop", size, BACKGROUND_FORMAT,
                    wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING), s.and_then(|s| s.frost)),
            };
            let source = crop.create_view(&Default::default());
            let p = &self.pipelines.frost;
            let frost = if !needs_frost { None } else if let Some(mut frost) = reuse {
                frost.source = frost.source_group_with_composer(device, p, &self.uniform, &self.lens_input_uniform, wallpaper, &source);
                Some(frost)
            } else {
                Some(lens::FrostFrame::new_with_composer(device, p, frame.size, &self.uniform, &self.lens_input_uniform, wallpaper, &source))
            };
            let group = self.pipelines.lens.optical_group_with_composer(device, &self.uniform, &self.buffers,
                wallpaper, hdr, &frame.reflected_view, &frame.guide_view,
                &self.lens_input_uniform, &self.ui_material_buffer, &self.ui_lights_buffer, &self.ui_style_buffer,
                &frame.frost, &source, frost.as_ref().unwrap_or(&frame.frost), cache);
            frame.transcript = Some(TranscriptFrame { crop, frost, lights: self.ui_lights_buffer.clone(), cache: cache.cloned(), optics: group });
        }
        let source = frame.transcript.as_ref().unwrap();
        fn at(texture: &wgpu::Texture, origin: wgpu::Origin3d) -> wgpu::TexelCopyTextureInfo<'_> {
            wgpu::TexelCopyTextureInfo { origin, ..texture.as_image_copy() }
        }
        encoder.copy_texture_to_texture(at(&frame.background_texture, origin), at(&frame.hdr, origin), extent);
        replay(encoder, hdr)?;
        encoder.copy_texture_to_texture(at(&frame.hdr, origin), source.crop.as_image_copy(), extent);
        if let Some(frost) = &source.frost {
            frost.encode(encoder, &self.pipelines.frost,
                gpu_frame.map(|frame| frame.compute_writes(Stage::TranscriptFrost)));
        }
        Ok(())
    }
}
