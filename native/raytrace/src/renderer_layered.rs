//! Bounded semantic depth peeling for the shared Screen recipe. A seat is
//! shaded once; equal-depth peers retain reverse paint replacement semantics.
use super::*;
use super::transcript::{Paint, Replay, SOURCE_SIDEBAR, copy_rect};

// Index 0 is the public resolve/GPUI plane. Count backwards so it always
// receives the last write, including a final light-only color pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Target {
    pub(super) color: usize,
    pub(super) guide: usize,
    pub(super) first: bool,
}

impl Target {
    fn new(index: usize, total: usize, optical_left: usize) -> Self {
        Self { color: (total - index - 1) % 2, guide: 1 - optical_left % 2, first: index == 0 }
    }
}

pub(super) type Groups = Vec<(Target, wgpu::BindGroup)>;

// A binding depends only on which pair is read/written, not seat geometry.
// The enclosing frame, light table or replay atlas owns its lifetime.
pub(super) fn binding(groups: &mut Groups, target: Target, create: impl FnOnce() -> wgpu::BindGroup) -> &wgpu::BindGroup {
    if let Some(i) = groups.iter().position(|(key, _)| *key == target) { return &groups[i].1; }
    groups.push((target, create()));
    &groups.last().unwrap().1
}

pub(super) struct LayeredFrame {
    pub(super) colors: [wgpu::TextureView; 2],
    pub(super) guides: [wgpu::TextureView; 2],
    frost: lens::FrostFrame,
    hdr_seed: wgpu::BindGroup,
    pub(super) input: wgpu::Buffer,
    pub(super) replay_input: wgpu::Buffer,
    selectors: Option<(Vec<u32>, wgpu::Buffer)>,
    wall: Groups,
    direct: Groups,
}

impl LayeredFrame {
    pub(super) fn invalidate_optics(&mut self) {
        self.wall.clear();
        self.direct.clear();
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Seat { rank: u32, depth: f32, light_lower: f32 }

pub(super) fn image_bytes(size: (u32,u32)) -> Option<u64> {
    (u64::from(size.0)*u64::from(size.1)).checked_mul(24)?
        .checked_add(lens::FrostFrame::byte_size(size)?)
}

#[cfg(test)]
thread_local! { static SINGLE_APPROXIMATION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

/// Regression/measurement baseline only: the historical nearest-face recipe.
/// Identical geometry and sources; deliberately not visually equivalent.
#[cfg(test)]
pub(super) struct SingleApproximation(bool);
#[cfg(test)]
pub(super) fn single_approximation() -> bool { SINGLE_APPROXIMATION.with(|s|s.get()) }
#[cfg(test)]
impl SingleApproximation {
    pub(super) fn enter() -> Self { Self(SINGLE_APPROXIMATION.with(|s| s.replace(true))) }
}
#[cfg(test)]
impl Drop for SingleApproximation {
    fn drop(&mut self) { SINGLE_APPROXIMATION.with(|s| s.set(self.0)); }
}

#[derive(Default)]
pub(super) struct Plan {
    surfaces: Vec<(u32, f32, [f32; 4])>,
    transient_count: usize,
    pub(super) overlap: bool,
}

/// Borrows one measured layout through admission and encoding. No mutable
/// access to geometry, lights or appearance while a frame is being planned.
pub struct GlassFrame<'a> {
    pub(super) renderer: &'a mut Renderer,
    pub(super) plan: Plan,
}

impl std::ops::Deref for GlassFrame<'_> {
    type Target = Renderer;
    fn deref(&self) -> &Renderer { self.renderer }
}

impl GlassFrame<'_> {
    pub fn transcript_guide_view(&self) -> Option<wgpu::TextureView> {
        self.renderer.replay_guide(self.plan.overlap)
    }

    pub fn render_into(&mut self, moving: bool, forced_colors: bool, view: &wgpu::TextureView) -> Result<(), String> {
        self.renderer.render_target(moving, forced_colors, view, None, &self.plan)
    }
}

impl Renderer {
    pub fn glass_frame(&mut self) -> GlassFrame<'_> {
        GlassFrame { plan: self.layer_plan(), renderer: self }
    }

    /// Stable same-frame ownership for composited replay. Single-seat frames
    /// skip retirement snapshots entirely; layered Popup replay sees the already
    /// composed Lower/Topbar coverage within its replay crop on this encoder.
    pub fn transcript_guide_view(&self) -> Option<wgpu::TextureView> {
        self.replay_guide(self.layer_plan().overlap)
    }

    fn replay_guide(&self, overlap: bool) -> Option<wgpu::TextureView> {
        if !overlap { return None; }
        Some(self.optics.as_ref()?.frame.guide_view.clone())
    }

    /// One reusable before/after HDR16 snapshot pair for Popup's local replay.
    pub fn composited_source_temporary_bytes(rect: [u32;4]) -> Option<u64> {
        u64::from(rect[2]).checked_mul(u64::from(rect[3]))?.checked_mul(16)
    }

    #[cfg(test)]
    pub(super) fn layered_seats(&self) -> Vec<Seat> {
        self.layer_plan().seats(self, false)
    }

    pub(super) fn layer_plan(&self) -> Plan {
        if !self.glass { return Plan::default(); }
        let mut surfaces = self.chat_glass.optical_layers();
        let transient_count = surfaces.len();
        for p in &self.scene.primitives {
            if !(3000..=3003).contains(&p.data[3]) || !self.element_values(u64::from(p.data[3])).glass { continue; }
            if p.data[3] == 3000 && !self.composer_visible { continue; }
            // Match lens_registered: retired/degenerate structural panes have no seat.
            let kind = if p.data[3] == 3001 { 3 } else { 2 };
            if p.data[0] != kind || p.data[1] as usize >= self.scene.materials.len() ||
                !p.b[..3].iter().all(|v| *v > 0.0) { continue; }
            // The mounted attachment shares local Raised's physical depth order.
            let rank = if p.data[3] == 3001 { 4 } else { 3 };
            surfaces.push((rank,p.a[2]+p.b[2], [p.a[0]-p.b[0],p.a[1]-p.b[1],p.a[0]+p.b[0],p.a[1]+p.b[1]]));
        }
        let overlap = surfaces.iter().enumerate().any(|(i,a)| surfaces[i+1..].iter().any(|b|
            (a.0 != b.0 || a.1.to_bits() != b.1.to_bits()) &&
            a.2[0] < b.2[2] && b.2[0] < a.2[2] && a.2[1] < b.2[3] && b.2[1] < a.2[3]));
        #[cfg(test)]
        let overlap = overlap && !single_approximation();
        Plan { surfaces, transient_count, overlap }
    }
}

impl Plan {
    pub(super) fn foreground(&self, index: usize) -> Option<(u32, f32)> {
        (index < self.transient_count).then(|| {
            let (rank, depth, _) = self.surfaces[index];
            (rank, depth)
        })
    }

    pub(super) fn seats(&self, renderer: &Renderer, sidebar: bool) -> Vec<Seat> {
        // A lone unread overlay also needs its own composed wall Frost seed.
        if !self.overlap && !(sidebar && renderer.glass) { return Vec::new(); }
        let mut seats: Vec<_> = self.surfaces.iter().map(|&(rank,depth,_)| Seat {rank,depth,light_lower:0.0}).collect();
        seats.sort_by(|a,b| a.rank.cmp(&b.rank).then(a.depth.total_cmp(&b.depth)));
        seats.dedup_by(|a,b| a.rank == b.rank && a.depth.to_bits() == b.depth.to_bits());
        if renderer.ui_lights.is_empty() && renderer.ui_material_snapshot.emission.is_none() { return seats; }
        // Direct lights are partitioned by their shader-evaluated mount plane.
        // Scopes place Body behind the structural seat; above that seat the
        // real depth intervals put each lamp before its next receiving pane.
        let mut ordered = Vec::new();
        let mut lower = f32::NEG_INFINITY;
        for seat in seats {
            if seat.rank >= 4 && seat.depth > lower {
                ordered.push(Seat {rank:6,depth:seat.depth,light_lower:lower});
                lower = seat.depth;
            }
            ordered.push(seat);
        }
        ordered.push(Seat {rank:6,depth:f32::INFINITY,light_lower:lower});
        ordered
    }
}

fn clear_guide(encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
    let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("retire composed replay coverage"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, depth_slice:None,
            resolve_target:None, ops:wgpu::Operations {load:wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),store:wgpu::StoreOp::Store} })],
        ..Default::default()
    });
}

impl Optics {
    pub(super) fn clear_transcript_guide(&self, encoder: &mut wgpu::CommandEncoder) {
        clear_guide(encoder,&self.frame.guide_view);
    }

    pub(super) fn encode_layered(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder,
        seats: &[Seat], foreground_seat: Option<(u32, f32)>, mut transcript: Option<TranscriptPaint<'_>>, frost: ReplayFrost,
        media: Option<&wgpu::TextureView>, mut gpu_frame: Option<&mut crate::gpu_timings::GpuFrame>,
    ) -> Result<(),String> {
        let timing_end = gpu_frame.as_mut().map(|f| f.begin_layered_span(encoder));
        let frame = &mut self.frame;
        if frame.layered.is_none() {
            let color = frame_texture(device,"Screen alternate HDR",frame.size,HDR_FORMAT,frame.hdr.usage());
            let guide = frame_texture(device,"Screen alternate ownership",frame.size,GUIDE_FORMAT,frame.guide.usage());
            let colors = [frame.hdr_view.clone(), color.create_view(&Default::default())];
            let guides = [frame.guide_view.clone(), guide.create_view(&Default::default())];
            let frost_input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label:Some("Screen linear Frost input"),contents:&[0;80],usage:wgpu::BufferUsages::UNIFORM});
            let frost = lens::FrostFrame::new(device,&self.pipelines.frost,frame.size,
                &self.uniform,&frost_input,&colors[1]);
            let hdr_seed = frost.source_group(device,&self.pipelines.frost,&self.uniform,&frost_input,&colors[0]);
            let input = |label| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label),
                size: lens::LENS_INPUT_SIZE, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false });
            frame.layered = Some(LayeredFrame { colors, guides, frost, hdr_seed,
                input: input("Screen seat input"), replay_input: input("composed replay Frost input"),
                selectors: None, wall: Vec::new(), direct: Vec::new() });
            if let Some(source) = &mut frame.transcript { source.invalidate_optics(); }
        }
        let layer = frame.layered.as_mut().unwrap();
        // Same-size current sources repaint every admitted band before it is
        // sampled. Retain their crop/Frost allocations; no-source retirement
        // still releases the old replay graph immediately.
        let sidebar = transcript.as_ref().and_then(|(_, paint)| paint.sidebar);
        let request_depth = transcript.as_ref().and_then(|(_, paint)| paint.request_depth);
        let has_atlas = transcript.as_ref().is_some_and(|(crops, _)| crops.atlas().is_some());
        if !has_atlas { frame.transcript = None; }
        // Immutable packed records; only encoder-ordered copies modify the shared
        // input between dispatches. Record zero supplies inactive XY and linear mode.
        // The optional tail stores the sidebar scissor's two opposite corners.
        let initial = media.map(|_| Seat { rank: 7, depth: 0., light_lower: 0. });
        let ordered = initial.iter().chain(seats);
        let records = [u32::MAX, u32::MAX, 1].into_iter()
            .chain(ordered.clone().flat_map(|s| [s.rank, s.depth.to_bits(), s.light_lower.to_bits()]))
            .chain(sidebar.into_iter().flat_map(|([x, y, w, h], _)| [x, y, x + w, y + h]));
        if layer.selectors.as_ref().is_none_or(|(old, _)| !old.iter().copied().eq(records.clone())) {
            let words: Vec<_> = records.collect();
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Screen seat selectors"), contents: bytemuck::cast_slice(&words),
                usage: wgpu::BufferUsages::COPY_SRC });
            layer.selectors = Some((words, buffer));
        }
        let selectors = layer.selectors.as_ref().unwrap().1.clone();
        if has_atlas {
            encoder.copy_buffer_to_buffer(&self.lens_input_uniform, 0, &layer.replay_input, 0, lens::LENS_INPUT_SIZE);
            encoder.copy_buffer_to_buffer(&selectors, 8, &layer.replay_input, 4, 4);
        }
        let total = seats.len() + usize::from(initial.is_some());
        let mut optical_left = ordered.clone().filter(|seat| seat.rank != 6).count();
        clear_guide(encoder, &layer.guides[optical_left % 2]);
        let mut body_replayed = false;
        let mut popup_replayed = false;
        for (index, seat) in ordered.enumerate() {
            let target = Target::new(index, total, optical_left);
            if !body_replayed && seat.rank >= 3 && seat.rank != 7 {
                if has_atlas && let Some((crops,paint)) = &mut transcript {
                    self.encode_transcript_phase(device,encoder,*crops,frost,&mut paint.replay,3,Some(target),None)?;
                }
                body_replayed = true;
            }
            // Capture only immediately before the actual source owner's seat:
            // lower Popup depths and their light intervals must already be composed.
            let owns_foreground = foreground_seat.is_some_and(|(rank, depth)|
                seat.rank == rank && seat.depth.to_bits() == depth.to_bits());
            if !popup_replayed && owns_foreground {
                if let Some((crops,paint)) = &mut transcript {
                    self.encode_transcript_phase(device,encoder,*crops,frost,&mut paint.replay,4,Some(target),None)?;
                }
                popup_replayed = true;
            }
            let frame = &mut self.frame;
            let layer = frame.layered.as_mut().unwrap();
            let background = if target.first { &frame.background_view } else { &layer.colors[1 - target.color] };
            let hdr = &layer.colors[target.color];
            let previous = &layer.guides[1 - target.guide];
            let input = &layer.input;
            let offset = (index as u64 + 1) * 12;
            encoder.copy_buffer_to_buffer(&self.lens_input_uniform, 0, input, 0, lens::LENS_INPUT_SIZE);
            encoder.copy_buffer_to_buffer(&selectors, offset, input, 4, 8);
            // Seed only this seat's wall Frost with sidebar ink. The deduplicated
            // rank/depth pair runs once even for the expanded two-piece overlay.
            let sidebar_rect = if let Some((rect, depth)) = sidebar
                && seat.rank == 5 && seat.depth.to_bits() == depth.to_bits()
                && let Some((_, Paint { replay: Replay::Independent(paint), .. })) = &mut transcript
            {
                copy_rect(encoder, background.texture(), hdr.texture(), rect);
                paint(encoder, background, SOURCE_SIDEBAR)?;
                Some(rect)
            } else { None };
            // Keep the original Lower crop on the request panel's own seat.
            // Its transcript was painted before either set of sharp controls.
            if seat.rank != 3 && !(seat.rank == 5 && request_depth == Some(seat.depth)) {
                // Keep ZW intact: Popup row offsets still use their heights.
                let (start, end) = if sidebar_rect.is_some() { (selectors.size() - 16, selectors.size() - 8) } else { (0, 0) };
                encoder.copy_buffer_to_buffer(&selectors, start, input, lens::LENS_COMPOSER_CROP_OFFSET, 8);
                encoder.copy_buffer_to_buffer(&selectors, end, input, lens::LENS_TOPBAR_CROP_OFFSET, 8);
            }
            if !owns_foreground { encoder.copy_buffer_to_buffer(&selectors, 0, input, 48, 8); }
            if seat.rank == 6 {
                encoder.copy_buffer_to_buffer(&selectors, offset + 8, input, 16, 4);
                let resolve = binding(&mut layer.direct, target, || self.pipelines.lens.resolve_group(device,
                    &self.uniform, background, previous, &frame.reflected_view, input,
                    &self.buffers, &self.ui_material_buffer, &self.ui_lights_buffer, &self.ui_style_buffer));
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("Screen direct seat capture"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: hdr,
                        depth_slice: None, resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
                    ..Default::default() });
                pass.set_pipeline(&self.pipelines.lens.capture);
                pass.set_bind_group(0, resolve, &[]);
                pass.draw(0..3, 0..1);
                continue;
            }
            optical_left -= 1;
            // The first seat reads the original wall and its existing pyramid.
            // Later seats read linear HDR (alpha now carries a display key).
            let first_sidebar = target.first && sidebar_rect.is_some();
            let wall_frost = if first_sidebar {
                // A standalone unread panel seeds just the temporary chain;
                // keep the original wall Frost valid for the next frame.
                let seed = layer.frost.source_group(device, &self.pipelines.frost, &self.uniform, input, background);
                layer.frost.encode_from(encoder, &self.pipelines.frost, &seed, None);
                &layer.frost
            } else if target.first {
                &frame.frost
            } else {
                let seed = if target.color == 0 { &layer.frost.source } else { &layer.hdr_seed };
                layer.frost.encode_from(encoder, &self.pipelines.frost, seed, None);
                &layer.frost
            };
            if let Some(rect) = sidebar_rect {
                copy_rect(encoder, hdr.texture(), background.texture(), rect);
            }
            let optical = |wall: &wgpu::TextureView, crop: &wgpu::TextureView, replay: &lens::FrostFrame|
                self.pipelines.lens.optical_group_layered(device, &self.uniform, &self.buffers,
                    wall, hdr, &frame.reflected_view, &layer.guides[target.guide], input,
                    &self.ui_material_buffer, &self.ui_lights_buffer, &self.ui_style_buffer,
                    wall_frost, crop, replay, previous);
            let temporary;
            let group = if seat.rank == 7 || first_sidebar {
                let source = frame.transcript.as_ref().filter(|_| body_replayed);
                temporary = optical(media.unwrap_or(background), source.map_or(background, |s| &s.view),
                    source.and_then(|s| s.frost.as_ref()).unwrap_or(wall_frost));
                &temporary
            } else if (body_replayed || popup_replayed) && let Some(source) = &mut frame.transcript {
                binding(&mut source.groups, target, ||
                    optical(background, &source.view, source.frost.as_ref().unwrap_or(wall_frost)))
            } else {
                binding(&mut layer.wall, target, || optical(background, background, wall_frost))
            };
            compute(encoder, &self.pipelines.lens.compute, group, frame.size, None);
        }
        if let (Some(frame),Some(end)) = (gpu_frame,timing_end) { frame.end_layered_span(encoder,end); }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn light_passes_rotate_color_only_and_finish_on_public_planes() {
        for ranks in [&[5][..], &[3, 5], &[1, 3, 4], &[6, 4, 6], &[7, 1, 3, 6, 4, 6, 5, 6]] {
            let mut left = ranks.iter().filter(|&&rank| rank != 6).count();
            let mut color = None;
            let mut guide = left % 2;
            for (index, &rank) in ranks.iter().enumerate() {
                let target = Target::new(index, ranks.len(), left);
                assert_eq!(color, (!target.first).then_some(1 - target.color));
                assert_eq!(guide, 1 - target.guide);
                color = Some(target.color);
                if rank != 6 {
                    guide = target.guide;
                    left -= 1;
                }
            }
            assert_eq!((color, guide), (Some(0), 0));
        }
    }

    #[test]
    fn composed_images_charge_two_full_images_and_frost() {
        assert_eq!(image_bytes((64,32)),Some(64*32*24+lens::FrostFrame::byte_size((64,32)).unwrap()));
        assert_eq!(image_bytes((u32::MAX,u32::MAX)),None);
        assert_eq!(Renderer::composited_source_temporary_bytes([0,0,10,20]),Some(3200));
        let size = (5000, 3020);
        let host = 32 * 1024 * 1024;
        assert!(image_bytes(size).and_then(|bytes| bytes.checked_add(host)).is_some());
        assert!(image_bytes(size).is_some());
    }
}
