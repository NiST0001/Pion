//! Bounded semantic depth peeling for the shared Screen recipe. A seat is
//! shaded once; equal-depth peers retain reverse paint replacement semantics.
use super::*;

pub(super) struct LayeredFrame {
    pub(super) composite: wgpu::Texture,
    pub(super) composite_view: wgpu::TextureView,
    previous: wgpu::Texture,
    pub(super) previous_view: wgpu::TextureView,
    pub(super) frost: lens::FrostFrame,
    pub(super) input: wgpu::Buffer,
    pub(super) replay_input: wgpu::Buffer,
    selectors: Option<(Vec<[u32; 3]>, wgpu::Buffer)>,
    pub(super) wall: Option<wgpu::BindGroup>,
    pub(super) direct: Option<wgpu::BindGroup>,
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

impl Renderer {
    /// Stable same-frame ownership for composited replay. Single-seat frames
    /// skip retirement snapshots entirely; layered Popup replay sees the already
    /// composed Lower/Topbar coverage on this same encoder.
    pub fn transcript_guide_view(&self) -> Option<wgpu::TextureView> {
        if self.layered_seats().is_empty() { return None; }
        Some(self.optics.as_ref()?.frame.guide_view.clone())
    }

    /// One reusable before/after HDR16 snapshot pair for Popup's local replay.
    pub fn composited_source_temporary_bytes(rect: [u32;4]) -> Option<u64> {
        u64::from(rect[2]).checked_mul(u64::from(rect[3]))?.checked_mul(16)
    }

    pub(super) fn layered_seats(&self) -> Vec<Seat> {
        #[cfg(test)]
        if SINGLE_APPROXIMATION.with(|s| s.get()) { return Vec::new(); }
        if !self.glass { return Vec::new(); }
        let mut surfaces = self.chat_glass.optical_layers();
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
        let overlaps = surfaces.iter().enumerate().any(|(i,a)| surfaces[i+1..].iter().any(|b|
            (a.0 != b.0 || a.1.to_bits() != b.1.to_bits()) &&
            a.2[0] < b.2[2] && b.2[0] < a.2[2] && a.2[1] < b.2[3] && b.2[1] < a.2[3]));
        if !overlaps { return Vec::new(); }
        let mut seats: Vec<_> = surfaces.into_iter().map(|(rank,depth,_)| Seat {rank,depth,light_lower:0.0}).collect();
        seats.sort_by(|a,b| a.rank.cmp(&b.rank).then(a.depth.total_cmp(&b.depth)));
        seats.dedup_by(|a,b| a.rank == b.rank && a.depth.to_bits() == b.depth.to_bits());
        if self.ui_lights.is_empty() && self.ui_material_snapshot.emission.is_none() { return seats; }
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
            use wgpu::TextureUsages as U;
            let composite = frame_texture(device,"Screen composed underlay",frame.size,HDR_FORMAT,
                U::COPY_SRC|U::COPY_DST|U::TEXTURE_BINDING|U::RENDER_ATTACHMENT);
            let composite_view = composite.create_view(&Default::default());
            let previous = frame_texture(device,"Screen previous ownership",frame.size,GUIDE_FORMAT,
                U::COPY_DST|U::TEXTURE_BINDING|U::RENDER_ATTACHMENT);
            let previous_view = previous.create_view(&Default::default());
            let frost_input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label:Some("Screen linear Frost input"),contents:&[0;80],usage:wgpu::BufferUsages::UNIFORM});
            let frost = lens::FrostFrame::new(device,&self.pipelines.frost,frame.size,
                &self.uniform,&frost_input,&composite_view);
            let input = |label| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label),
                size: lens::LENS_INPUT_SIZE, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false });
            frame.layered = Some(LayeredFrame { composite, composite_view, previous, previous_view, frost,
                input: input("Screen seat input"), replay_input: input("composed replay Frost input"),
                selectors: None, wall: None, direct: None });
            if let Some(source) = &mut frame.transcript { source.invalidate_optics(); }
        }
        let extent = wgpu::Extent3d {width:frame.size.0,height:frame.size.1,depth_or_array_layers:1};
        let layer = frame.layered.as_mut().unwrap();
        encoder.copy_texture_to_texture(frame.background_texture.as_image_copy(),layer.composite.as_image_copy(),extent);
        clear_guide(encoder,&layer.previous_view);
        clear_guide(encoder,&frame.guide_view);
        // Same-size current sources repaint every admitted band before it is
        // sampled. Retain their crop/Frost allocations; no-source retirement
        // still releases the old replay graph immediately.
        if transcript.is_none() { frame.transcript = None; }
        // Immutable packed records; only encoder-ordered copies modify the shared
        // input between dispatches. Record zero supplies inactive XY and linear mode.
        let initial = media.map(|_| Seat { rank: 7, depth: 0., light_lower: 0. });
        let ordered = initial.iter().chain(seats);
        let records = std::iter::once([u32::MAX, u32::MAX, 1]).chain(ordered.clone()
            .map(|s| [s.rank, s.depth.to_bits(), s.light_lower.to_bits()]));
        if layer.selectors.as_ref().is_none_or(|(old, _)| !old.iter().copied().eq(records.clone())) {
            let words: Vec<_> = records.collect();
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Screen seat selectors"), contents: bytemuck::cast_slice(&words),
                usage: wgpu::BufferUsages::COPY_SRC });
            layer.selectors = Some((words, buffer));
        }
        let selectors = layer.selectors.as_ref().unwrap().1.clone();
        if transcript.is_some() {
            encoder.copy_buffer_to_buffer(&self.lens_input_uniform, 0, &layer.replay_input, 0, lens::LENS_INPUT_SIZE);
            encoder.copy_buffer_to_buffer(&selectors, 8, &layer.replay_input, 4, 4);
        }
        let last_optical = seats.iter().rposition(|s| s.rank != 6).unwrap() + usize::from(media.is_some());
        let mut hdr_current = false;
        let mut body_replayed = false;
        let mut popup_replayed = false;
        let mut ordered = ordered.enumerate().peekable();
        while let Some((index, seat)) = ordered.next() {
            if !body_replayed && seat.rank >= 3 && seat.rank != 7 {
                if let Some((crops,paint)) = &mut transcript {
                    self.encode_transcript_phase(device,encoder,*crops,frost,&mut paint.replay,3,true,None)?;
                    hdr_current = false;
                }
                body_replayed = true;
            }
            // Capture only immediately before the actual source owner's seat:
            // lower Popup depths and their light intervals must already be composed.
            let owns_foreground = foreground_seat.is_some_and(|(rank, depth)|
                seat.rank == rank && seat.depth.to_bits() == depth.to_bits());
            if !popup_replayed && owns_foreground {
                if let Some((crops,paint)) = &mut transcript {
                    self.encode_transcript_phase(device,encoder,*crops,frost,&mut paint.replay,4,true,None)?;
                    hdr_current = false;
                }
                popup_replayed = true;
            }
            let frame = &mut self.frame;
            let layer = frame.layered.as_mut().unwrap();
            let input = &layer.input;
            let offset = (index as u64 + 1) * 12;
            encoder.copy_buffer_to_buffer(&self.lens_input_uniform, 0, input, 0, lens::LENS_INPUT_SIZE);
            encoder.copy_buffer_to_buffer(&selectors, offset, input, 4, 8);
            if seat.rank != 3 {
                encoder.copy_buffer_to_buffer(&selectors, 0, input, 16, 8);
                encoder.copy_buffer_to_buffer(&selectors, 0, input, 32, 8);
            }
            if !owns_foreground { encoder.copy_buffer_to_buffer(&selectors, 0, input, 48, 8); }
            if seat.rank == 6 {
                encoder.copy_buffer_to_buffer(&selectors, offset + 8, input, 16, 4);
                if !hdr_current {
                    encoder.copy_texture_to_texture(layer.composite.as_image_copy(), frame.hdr.as_image_copy(), extent);
                }
                let resolve = layer.direct.get_or_insert_with(|| self.pipelines.lens.resolve_group(device,
                    &self.uniform, &frame.hdr_view, &frame.guide_view, &frame.reflected_view, input,
                    &self.buffers, &self.ui_material_buffer, &self.ui_lights_buffer, &self.ui_style_buffer));
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("Screen direct seat capture"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &layer.composite_view,
                        depth_slice: None, resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
                    ..Default::default() });
                pass.set_pipeline(&self.pipelines.lens.capture);
                pass.set_bind_group(0, &*resolve, &[]);
                pass.draw(0..3, 0..1);
                hdr_current = false;
            } else {
                layer.frost.encode(encoder, &self.pipelines.frost, None);
                let wall = |background: &wgpu::TextureView| self.pipelines.lens.optical_group_layered(device,
                    &self.uniform, &self.buffers, background, &frame.hdr_view, &frame.reflected_view,
                    &frame.guide_view, input, &self.ui_material_buffer, &self.ui_lights_buffer, &self.ui_style_buffer,
                    &layer.frost, &layer.composite_view, &layer.frost, &layer.previous_view);
                let media_group;
                let group = if seat.rank == 7 {
                    media_group = wall(media.unwrap());
                    &media_group
                } else if (body_replayed || popup_replayed) && let Some(source) = &frame.transcript {
                    source.optical_binding()
                } else {
                    layer.wall.get_or_insert_with(|| wall(&layer.composite_view))
                };
                compute(encoder, &self.pipelines.lens.compute, group, frame.size, None);
                hdr_current = true;
                // Optical capture was an identity load/store. A following direct
                // interval can consume HDR itself, unless replay needs it as scratch.
                if let Some((_, next)) = ordered.peek()
                    && (next.rank != 6 || (!body_replayed && transcript.is_some()))
                {
                    encoder.copy_texture_to_texture(frame.hdr.as_image_copy(), layer.composite.as_image_copy(), extent);
                }
                if index < last_optical {
                    encoder.copy_texture_to_texture(frame.guide.as_image_copy(), layer.previous.as_image_copy(), extent);
                }
            }
        }
        if !hdr_current {
            let frame = &self.frame;
            encoder.copy_texture_to_texture(frame.layered.as_ref().unwrap().composite.as_image_copy(),
                frame.hdr.as_image_copy(), extent);
        }
        if let (Some(frame),Some(end)) = (gpu_frame,timing_end) { frame.end_layered_span(encoder,end); }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
