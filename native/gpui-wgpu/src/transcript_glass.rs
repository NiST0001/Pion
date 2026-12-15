//! Ordered GPUI source capture and local removal of the covered sharp span.
use crate::REPLAY_SLOTS;
use bytemuck::{Pod, Zeroable};
use gpui::{
    Bounds, Hsla, PaintQuad, Pixels, PrimitiveBatch, Quad, ScaledPixels, Scene, TransformationMatrix, Window, fill, px,
};
use pion_ui::replay_atlas::{ReplayAtlas, local_bytes};
use std::rc::Rc;

#[path = "transcript_replay.rs"]
mod replay;
pub(crate) use replay::replay_batches;
#[path = "transcript_segments.rs"]
mod segments;
pub(crate) use segments::composited_segments;
#[path = "transcript_ink_retire.rs"]
mod ink_retire;
pub(crate) use ink_retire::InkRetire;
use replay::source_batches;

pub(super) const BEGIN: Hsla = Hsla {
    h: 0.137201,
    s: 0.795417,
    l: 0.327108,
    a: 0.,
};
pub(super) const END: Hsla = Hsla {
    h: 0.637201,
    ..BEGIN
};
const FOREGROUND_BEGIN: Hsla = Hsla { h: 0.237201, ..BEGIN };
const FOREGROUND_END: Hsla = Hsla { h: 0.737201, ..BEGIN };
pub(super) const TOPBAR_BEGIN: Hsla = Hsla { h: 0.337201, ..BEGIN };
pub(super) const TOPBAR_END: Hsla = Hsla { h: 0.837201, ..BEGIN };
const SIDEBAR_BEGIN: Hsla = Hsla { h: 0.437201, ..BEGIN };
const SIDEBAR_END: Hsla = Hsla { h: 0.937201, ..BEGIN };
// Marker routing only; the actual sidebar overlay owns its measured glass face.
pub(crate) const SIDEBAR_OWNER: u32 = 3002;
pub(crate) const TOPBAR_OWNER: u32 = 3003;

/// Mark the topbar's actual body paint independently of Composer and popups.
pub fn paint_topbar_glass_body<R>(window: &mut Window, bounds: Bounds<Pixels>, paint: impl FnOnce(&mut Window) -> R) -> R {
    paint_topbar_glass_barrier(window, bounds, false);
    let result = paint(window);
    paint_topbar_glass_barrier(window, bounds, true);
    result
}

/// Paint the transcript once, between two invisible barriers at the measured composer bounds.
/// Call in ordinary sibling paint order (outside an enclosing `paint_layer`) and paint the
/// composer and other foreground after this call. Use a content mask that covers the composer.
/// Deferred transcript draws are outside the scope. Inside a parent layer the markers inherit
/// the same order, so the renderer leaves the transcript sharp at normal contrast.
/// Supports one composer per native window frame.
/// Pair with `UnderlayFrame::set_transcript_glass` in the same window/frame.
pub fn paint_transcript_glass<R>(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    paint: impl FnOnce(&mut Window) -> R,
) -> R {
    if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
        return paint(window);
    }
    // Emit plain quads. A nested paint_layer would allocate a new order even inside
    // a parent layer, incorrectly making the pair look valid while siblings inherit its order.
    let scale = window.scale_factor();
    window.paint_quad(marker(bounds, scale, BEGIN));
    let result = paint(window);
    window.paint_quad(marker(bounds, scale, END));
    result
}

/// Mark the lower sibling paint span for one measured foreground popup. Paint
/// its opening marker before the workspace and its closing marker before the
/// popup subtree; both must use the same bounds and a mask covering the crop.
/// Deferred paint and scopes inheriting the same layer order are not admitted.
pub fn paint_foreground_glass_barrier(window: &mut Window, bounds: Bounds<Pixels>, end: bool) {
    let tag = if end { FOREGROUND_END } else { FOREGROUND_BEGIN };
    window.paint_quad(marker(bounds, window.scale_factor(), tag));
}

/// Bracket the session list's paint, closing before the unread panel and bar.
/// Both markers use the same bounds covering the panel's local replay crop.
pub fn paint_sidebar_glass_barrier(window: &mut Window, bounds: Bounds<Pixels>, end: bool) {
    let tag = if end { SIDEBAR_END } else { SIDEBAR_BEGIN };
    window.paint_quad(marker(bounds, window.scale_factor(), tag));
}

/// Mark the body, before sharp topbar chrome and any popup foreground.
fn paint_topbar_glass_barrier(window: &mut Window, bounds: Bounds<Pixels>, end: bool) {
    window.paint_quad(marker(bounds, window.scale_factor(), if end { TOPBAR_END } else { TOPBAR_BEGIN }));
}

fn marker(bounds: Bounds<Pixels>, scale: f32, tag: Hsla) -> PaintQuad {
    // Pad for snapping and atlas outlines. A large radius keeps a transparent marker
    // whole; Window::paint_quad normally splits transparent fills into border strips.
    let barrier = bounds.dilate(px(8.) / scale);
    fill(barrier, BEGIN)
        .border_color(tag)
        .corner_radii(barrier.size.width.max(barrier.size.height))
}

/// The same logical, unrounded 45-degree chamfered footprint as the optical underlay.
#[derive(Clone, Copy, Debug)]
pub struct TranscriptGlass {
    pub bounds: Bounds<Pixels>,
    pub chamfer: Pixels,
}

#[repr(C, align(8))]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    crop_origin: [u32; 2],
    encode_srgb: u32,
    foreground_id: u32,
    atlas_y: u32,
    source_band: u32,
    _pad: [u32; 2],
}

// Independent of the Raytrace Frost arrays: GPUI still binds two 2D snapshots.
const _: () = assert!(size_of::<Params>() == 32);

/// Admission for this exact finished scene. Indices refer to its sorted quad array.
#[derive(Default)]
pub(crate) struct GlassSpan {
    pub crops: [Option<GlassCrop>; REPLAY_SLOTS],
    display_size: [u32; 2],
    pub attempted: u32,
    pub replayed: u32,
    pub replay_outline: Option<[u8; crate::text_outline::PARAMS_SIZE]>,
    pub owner: Option<GlassOwner>,
}

impl GlassSpan {
    pub(crate) fn admit(
        current: &mut Option<Self>, crop: GlassCrop, viewport_height: u32, max_dimension: u32,
        admit: impl FnOnce([u32; 4], u64) -> bool,
    ) -> Option<[u32; 4]> {
        let slot = crop.slot();
        let mut sizes = [None; REPLAY_SLOTS];
        if let Some(old) = current.as_ref() {
            if old.crops[slot].is_some() || old.crops().any(|c| c.scale != crop.scale) { return None; }
            sizes = old.crops.each_ref().map(|c| c.as_ref().map(GlassCrop::size));
        }
        sizes[slot] = Some(crop.size());
        let [lower, topbar, popup, sidebar] = sizes;
        let mut rows = [0; REPLAY_SLOTS];
        let mut size = [0; 2];
        let mut bytes = 0;
        if lower.is_some() || topbar.is_some() || popup.is_some() {
            let base = ReplayAtlas::new_with_foreground(lower, topbar, popup)?.drawer_capacity(viewport_height);
            size = base.size;
            bytes = base.bytes;
            rows[1] = base.topbar_y.unwrap_or_default();
            rows[2] = base.foreground_y.unwrap_or_default();
        }
        if let Some([width, height]) = sidebar {
            // The sidebar paints straight into the composited HDR target. Append
            // rows only to the display pair, leaving the optical atlas unchanged.
            rows[3] = size[1];
            size = [size[0].max(width), size[1].checked_add(height)?];
            // Each half of the shared charge is 8 B/px: linear, then display pair.
            bytes = bytes / 2 + local_bytes(size)? / 2;
        }
        let rect = crop.rect();
        if size.into_iter().any(|n| n > max_dimension) || !admit(rect, bytes) { return None; }
        let span = current.get_or_insert_with(Self::default);
        span.crops[slot] = Some(crop);
        span.display_size = size;
        for (crop, row) in span.crops.iter_mut().zip(rows) {
            if let Some(crop) = crop { crop.place_at(row); }
        }
        Some(rect)
    }

    pub(crate) fn crops(&self) -> impl Iterator<Item = &GlassCrop> {
        self.crops.iter().flatten()
    }

    pub(crate) fn bands(&self) -> u32 {
        self.crops().fold(0, |mask, crop| mask | crop.band())
    }

    pub(crate) fn events(&self) -> Vec<(usize, usize, bool)> {
        let mut events: Vec<_> = self.crops().flat_map(|crop| {
            [(crop.barriers[0], crop.slot(), false), (crop.barriers[1], crop.slot(), true)]
        }).collect();
        events.sort_unstable_by_key(|event| event.0);
        events
    }

    pub(crate) fn atlas_extent(&self) -> wgpu::Extent3d {
        let [width, height] = self.display_size;
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 }
    }
}

pub(crate) struct GlassOwner {
    pub hdr: wgpu::TextureView,
    pub guide: wgpu::TextureView,
    pub reflected: wgpu::TextureView,
}

pub(crate) fn is_full_view(
    view: &wgpu::TextureView,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> bool {
    let texture = view.texture();
    (texture.width(), texture.height()) == size
        && texture.dimension() == wgpu::TextureDimension::D2
        && texture.depth_or_array_layers() == 1
        && texture.mip_level_count() == 1
        && texture.sample_count() == 1
        && texture.format() == format
        && texture.usage().contains(usage)
}

pub(crate) struct GlassCrop {
    params: Params,
    extent: wgpu::Extent3d,
    // Actual receiver bounds, before the atlas expands to whole device pixels.
    receiver: [f32; 4],
    pub(crate) barriers: [usize; 2],
    scale: f32,
}

impl GlassCrop {
    pub(crate) fn new(bounds: Bounds<Pixels>, scale: f32, target: &wgpu::Texture, foreground_id: u32) -> Option<Self> {
        use wgpu::TextureFormat::*;
        if !matches!(
            target.format(),
            Rgba8Unorm | Bgra8Unorm | Rgba8UnormSrgb | Bgra8UnormSrgb
        ) || !target.usage().contains(wgpu::TextureUsages::COPY_SRC)
            || target.sample_count() != 1
        {
            return None;
        }
        Self::geometry(
            bounds, scale, [target.width(), target.height()], !target.format().is_srgb(), foreground_id,
        )
    }

    fn geometry(
        bounds: Bounds<Pixels>,
        scale: f32,
        target: [u32; 2],
        encode_srgb: bool,
        foreground_id: u32,
    ) -> Option<Self> {
        let [left, top, right, bottom] =
            [bounds.left(), bounds.top(), bounds.right(), bounds.bottom()]
                .map(|v| v.as_f32() * scale);
        if ![left, top, right, bottom, scale].into_iter().all(f32::is_finite)
            || !(scale > 0. && right > left && bottom > top)
        {
            return None;
        }
        // Topbar uses exactly the centers in [lo, hi). A partially
        // intersected pixel with a covered center must keep its source ink.
        // Keep the legacy outward-AA crop for the lower owner.
        let centers = foreground_id == TOPBAR_OWNER;
        let near = [left, top].map(|v| if centers { center_bound(v) } else { v.floor() });
        let far = [right, bottom].map(|v| if centers { center_bound(v) } else { v.ceil() });
        let crop_origin = std::array::from_fn(|i| (near[i] as u32).min(target[i]));
        let [w, h] = std::array::from_fn(|i| (far[i] as u32).min(target[i]).saturating_sub(crop_origin[i]));
        local_bytes([w, h])?;
        Some(Self {
            receiver: [left.max(0.), top.max(0.), right.min(target[0] as f32), bottom.min(target[1] as f32)],
            params: Params {
                crop_origin,
                encode_srgb: u32::from(encode_srgb),
                foreground_id,
                atlas_y: 0,
                source_band: match foreground_id { 0 => 1, TOPBAR_OWNER => 2, SIDEBAR_OWNER => 8, _ => 4 },
                _pad: [0; 2],
            },
            extent: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            barriers: [0; 2],
            scale,
        })
    }

    fn size(&self) -> [u32; 2] { [self.extent.width, self.extent.height] }

    pub(crate) fn band(&self) -> u32 { self.params.source_band }

    pub(crate) fn slot(&self) -> usize { self.band().trailing_zeros() as usize }

    fn place_at(&mut self, atlas_y: u32) { self.params.atlas_y = atlas_y; }

    #[cfg(test)]
    fn disjoint(&self, other: &Self) -> bool {
        let [x, y, w, h] = self.rect();
        let [u, v, a, b] = other.rect();
        x + w <= u || u + a <= x || y + h <= v || v + b <= y
    }

    pub(crate) fn rect(&self) -> [u32; 4] {
        let [x, y] = self.params.crop_origin;
        [x, y, self.extent.width, self.extent.height]
    }

    pub(crate) fn barriers(&self, scene: &Scene) -> Option<[usize; 2]> {
        let mut begin = None;
        let mut end = None;
        let [begin_tag, end_tag] = match self.params.foreground_id {
            0 => [BEGIN, END],
            TOPBAR_OWNER => [TOPBAR_BEGIN, TOPBAR_END],
            SIDEBAR_OWNER => [SIDEBAR_BEGIN, SIDEBAR_END],
            _ => [FOREGROUND_BEGIN, FOREGROUND_END],
        };
        for (index, quad) in scene.quads.iter().enumerate() {
            if quad.background.as_solid() != Some(BEGIN) {
                continue;
            }
            let slot = match quad.border_color {
                tag if tag == begin_tag => &mut begin,
                tag if tag == end_tag => &mut end,
                _ => continue,
            };
            if slot.replace(index).is_some()
                || quad.border_widths != Default::default()
                || !self.covers(quad)
            {
                return None;
            }
        }
        let (begin, end) = (begin?, end?);
        (begin < end
            && scene.quads[begin].order < scene.quads[end].order
            && scene.quads[begin].bounds == scene.quads[end].bounds)
            .then_some([begin, end])
    }

    /// Conservative source-domain gate; the rectangle includes potential donors
    /// outside the chamfer. Actual receiver coverage comes from the optical owner.
    pub(crate) fn has_ink(&self, scene: &Scene, barriers: [usize; 2], title_glow: bool) -> bool {
        let hit = |bounds: Bounds<ScaledPixels>, mask: Bounds<ScaledPixels>| {
            self.intersects(bounds.intersect(&mask))
        };
        let projections = crate::projected_text::Projections::read(&scene.quads);
        let glyph = |order, bounds: Bounds<ScaledPixels>, mask, transform, tile: gpui::AtlasTile| {
            let (bounds, mask) = projections.geometry(order, bounds, mask);
            if title_glow || transform != TransformationMatrix::unit() { return self.intersects(mask); }
            // The bounded outline plus half a bilinear texel can enter the crop.
            let fringe = 0.5 * (bounds.size.width.0 / tile.bounds.size.width.0.max(1) as f32)
                .max(bounds.size.height.0 / tile.bounds.size.height.0.max(1) as f32);
            hit(bounds.dilate(ScaledPixels(4.0 + fringe)), mask)
        };
        source_batches(scene, barriers).any(|batch| match batch {
            PrimitiveBatch::Quads(r) => scene.quads[r].iter().any(|p| {
                (!p.background.is_transparent() || (p.border_color.a > 0. && p.border_widths != Default::default()))
                    && hit(p.bounds, p.content_mask.bounds)
            }),
            PrimitiveBatch::Shadows(r) => scene.shadows[r].iter().any(|p| {
                let bounds = if p.inset != 0 { p.element_bounds } else { p.bounds.dilate(p.blur_radius * 3.) };
                p.color.a > 0. && hit(bounds, p.content_mask.bounds)
            }),
            PrimitiveBatch::Paths(r) => scene.paths[r].iter().any(|p| {
                !p.vertices.is_empty() && !p.color.is_transparent() && self.intersects(p.clipped_bounds())
            }),
            PrimitiveBatch::Underlines(r) => scene.underlines[r].iter().any(|p| {
                let (bounds, mask) = projections.geometry(p.order, p.bounds, p.content_mask.bounds);
                p.color.a > 0. && hit(bounds, mask)
            }),
            // Transform and outline/title extension can exceed sprite bounds.
            PrimitiveBatch::MonochromeSprites { range, .. } => scene.monochrome_sprites[range].iter().any(|p| {
                p.color.a > 0. && glyph(p.order, p.bounds, p.content_mask.bounds, p.transformation, p.tile)
            }),
            PrimitiveBatch::SubpixelSprites { range, .. } => scene.subpixel_sprites[range].iter().any(|p| {
                p.color.a > 0. && glyph(p.order, p.bounds, p.content_mask.bounds, p.transformation, p.tile)
            }),
            PrimitiveBatch::PolychromeSprites { range, .. } => scene.polychrome_sprites[range].iter().any(|p| {
                p.opacity > 0. && hit(p.bounds, p.content_mask.bounds)
            }),
            PrimitiveBatch::Surfaces(_) => false,
        })
    }

    fn intersects(&self, bounds: Bounds<ScaledPixels>) -> bool {
        let [x, y] = self.params.crop_origin;
        // Intersect the raster bounds with the crop's range of pixel centers.
        let left = bounds.left().0.max(x as f32 + 0.5);
        let top = bounds.top().0.max(y as f32 + 0.5);
        let right = bounds.right().0.min((x + self.extent.width) as f32 - 0.5);
        let bottom = bounds.bottom().0.min((y + self.extent.height) as f32 - 0.5);
        left <= right && top <= bottom && !bounds.is_empty()
    }

    pub(crate) fn covers(&self, quad: &Quad) -> bool {
        let [x, y] = self.params.crop_origin;
        let clipped = quad.bounds.intersect(&quad.content_mask.bounds);
        let [l, t, r, b] = [clipped.left().0, clipped.top().0, clipped.right().0, clipped.bottom().0];
        if self.params.foreground_id == TOPBAR_OWNER {
            return !clipped.is_empty() && center_bound(l) <= x as f32 && center_bound(t) <= y as f32
                && center_bound(r) >= (x + self.extent.width) as f32
                && center_bound(b) >= (y + self.extent.height) as f32;
        }
        // The replay scissor may include the edge pixel; its ink still obeys
        // the original content mask. Require the real receiver, not the padded atlas.
        let [left, top, right, bottom] = self.receiver;
        !clipped.is_empty() && l <= left && t <= top && r >= right && b >= bottom
    }
}

fn center_bound(edge: f32) -> f32 { (f64::from(edge) - 0.5).ceil() as f32 }

pub(crate) struct GlassGpu {
    pipeline: wgpu::RenderPipeline,
    before: wgpu::Texture,
    after: wgpu::Texture,
    params: [wgpu::Buffer; REPLAY_SLOTS],
    before_view: wgpu::TextureView,
    after_view: wgpu::TextureView,
}

impl GlassGpu {
    pub(crate) fn prepare(
        cache: &mut Option<Rc<Self>>,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        span: &GlassSpan,
        owner: &GlassOwner,
    ) -> (Rc<Self>, [Option<wgpu::BindGroup>; REPLAY_SLOTS]) {
        let extent = span.atlas_extent();
        let same_format = cache.as_ref().filter(|gpu| gpu.before.format() == format);
        if same_format.is_none_or(|gpu| gpu.before.size() != extent) {
            let pipeline = same_format.map_or_else(
                || Self::pipeline(device, format),
                |gpu| gpu.pipeline.clone(),
            );
            *cache = Some(Rc::new(Self::new(device, format, extent, pipeline)));
        }
        let gpu = cache.as_ref().unwrap();
        let mut groups = [const { None }; REPLAY_SLOTS];
        // Independent parameter slots share a snapshot pair. The views that
        // carry ownership are bound to this frame only.
        for crop in span.crops() {
            let index = crop.slot();
            let params = &gpu.params[index];
            queue.write_buffer(params, 0, bytemuck::bytes_of(&crop.params));
            groups[index] = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("transcript-glass-mask"),
                layout: &gpu.pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: params.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&gpu.before_view) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&gpu.after_view) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&owner.hdr) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&owner.guide) },
                    wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&owner.reflected) },
                ],
            }));
        }
        (gpu.clone(), groups)
    }

    fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        size: wgpu::Extent3d,
        pipeline: wgpu::RenderPipeline,
    ) -> Self {
        let label = Some("transcript-glass");
        let srgb = format.add_srgb_suffix();
        let make_snapshot = || {
            device.create_texture(&wgpu::TextureDescriptor {
                label,
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: if format == srgb {
                    &[]
                } else {
                    std::slice::from_ref(&srgb)
                },
            })
        };
        let before = make_snapshot();
        let after = make_snapshot();
        let view = |texture: &wgpu::Texture| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(srgb),
                ..Default::default()
            })
        };
        let params = std::array::from_fn(|_| device.create_buffer(&wgpu::BufferDescriptor {
            label,
            size: size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
        let before_view = view(&before);
        let after_view = view(&after);
        Self { pipeline, before, after, params, before_view, after_view }
    }

    fn pipeline(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
        let label = Some("transcript-glass");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label,
            source: wgpu::ShaderSource::Wgsl(include_str!("transcript_glass.wgsl").into()),
        });
        let mut entries = vec![wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: std::num::NonZeroU64::new(size_of::<Params>() as u64),
            },
            count: None,
        }];
        entries.extend((1..=5).map(|binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                // Ownership is read with textureLoad, including the Rgba32Float guide.
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }));
        let group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label,
            entries: &entries,
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label,
            bind_group_layouts: &[Some(&group_layout)],
            immediate_size: 0,
        });
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label,
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_glass"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_glass"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        })
    }

    pub(crate) fn snapshot(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        crop: &GlassCrop,
        after_transcript: bool,
    ) {
        let [x, y] = crop.params.crop_origin;
        let source = wgpu::TexelCopyTextureInfo {
            origin: wgpu::Origin3d { x, y, z: 0 },
            ..target.as_image_copy()
        };
        let snapshot = if after_transcript {
            &self.after
        } else {
            &self.before
        };
        let destination = wgpu::TexelCopyTextureInfo {
            origin: wgpu::Origin3d { x: 0, y: crop.params.atlas_y, z: 0 },
            ..snapshot.as_image_copy()
        };
        encoder.copy_texture_to_texture(source, destination, crop.extent);
    }

    pub(crate) fn paint(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        group: &wgpu::BindGroup,
        crop: &GlassCrop,
        target: &wgpu::Texture,
    ) {
        let [x, y] = crop.params.crop_origin;
        pass.set_scissor_rect(x, y, crop.extent.width, crop.extent.height);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
        pass.set_scissor_rect(0, 0, target.width(), target.height());
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use gpui::{ContentMask, Underline, point, size};

    /// Real sorted GPUI paint, shared with the same-encoder headless regression.
    pub(crate) fn overlapping_sources_scene(encode_srgb: bool) -> (Scene, GlassSpan) {
        overlapping_sources_scene_offset(encode_srgb, 0.)
    }

    pub(crate) fn overlapping_sources_scene_offset(encode_srgb: bool, dx: f32) -> (Scene, GlassSpan) {
        let bounds = Bounds::new(point(px(8. + dx), px(8.)), size(px(16.), px(16.)));
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(32.), px(32.)));
        let left_clip = Bounds::new(point(px(0.), px(0.)), size(px(16. + dx), px(32.)));
        let mut scene = Scene::default();
        let quad = |q: PaintQuad, clip: Bounds<Pixels>| Quad {
            order: 0, bounds: q.bounds.scale(1.), content_mask: ContentMask { bounds: clip.scale(1.) },
            background: q.background, border_color: q.border_color, corner_radii: q.corner_radii.scale(1.),
            border_widths: q.border_widths.scale(1.), border_style: q.border_style,
        };
        for (q, clip) in [
            (marker(bounds, 1., FOREGROUND_BEGIN), viewport),
            (marker(bounds, 1., TOPBAR_BEGIN), viewport),
            (marker(bounds, 1., BEGIN), viewport),
            (fill(bounds, gpui::red()), left_clip),
            (marker(bounds, 1., END), viewport),
            (fill(Bounds::new(point(px(16. + dx), px(8.)), size(px(8.), px(16.))), gpui::blue()), viewport),
            (marker(bounds, 1., TOPBAR_END), viewport),
            (fill(Bounds::new(point(px(8. + dx), px(16.)), size(px(16.), px(8.))), gpui::rgb(0x00ff00)), viewport),
            (marker(bounds, 1., FOREGROUND_END), viewport),
            (fill(bounds, gpui::white()), viewport),
        ] { scene.insert_primitive(quad(q, clip)); }
        scene.finish();
        let make = |owner| {
            let mut crop = GlassCrop::geometry(bounds, 1., [32, 32], encode_srgb, owner).unwrap();
            crop.barriers = crop.barriers(&scene).expect("independent markers cover the receiver");
            assert!(crop.has_ink(&scene, crop.barriers, false));
            crop
        };
        let mut span = None;
        for owner in [0, 3102, TOPBAR_OWNER] {
            GlassSpan::admit(&mut span, make(owner), 32, 128, |_, _| true).unwrap();
        }
        let span = span.unwrap();
        for crop in span.crops() {
            let slot = crop.slot();
            let mut scissors = [None; REPLAY_SLOTS];
            scissors[slot] = Some(crop.rect());
            let plan: Vec<_> = replay_batches(&scene, crop.barriers, scissors, None).collect();
            assert!(!plan.is_empty());
            for (batch, mask) in plan {
                assert_eq!(mask, 1 << slot);
                if let PrimitiveBatch::Quads(range) = batch {
                    assert!(scene.quads[range].iter().all(|q| q.background.as_solid() != Some(gpui::white())));
                }
            }
        }
        assert_eq!(span.events(), vec![(0, 2, false), (1, 1, false), (2, 0, false),
            (4, 0, true), (6, 1, true), (8, 2, true)]);
        (scene, span)
    }

    #[test]
    fn three_sources_keep_nested_capture_events_and_separate_atlas_rows() {
        let bounds = Bounds::new(point(px(8.), px(8.)), size(px(20.), px(12.)));
        let make = |owner, barriers| {
            let mut crop = GlassCrop::geometry(bounds, 1.25, [100, 100], false, owner).unwrap();
            crop.barriers = barriers;
            crop
        };
        let mut span = None;
        for (owner, pair) in [(0, [3, 5]), (3102, [0, 8]), (TOPBAR_OWNER, [1, 6])] {
            GlassSpan::admit(&mut span, make(owner, pair), 45, 128, |_, bytes| {
                if owner == TOPBAR_OWNER { assert_eq!(bytes, 25 * 45 * 16); }
                true
            }).unwrap();
        }
        let span = span.unwrap();
        assert_eq!(span.bands(), 7);
        assert_eq!(span.events(), vec![(0, 2, false), (1, 1, false), (3, 0, false),
            (5, 0, true), (6, 1, true), (8, 2, true)]);
        let rows: Vec<_> = span.crops().map(|crop| (crop.band(), crop.params.atlas_y)).collect();
        assert_eq!(rows, vec![(1, 0), (2, 15), (4, 30)]);
        assert_eq!(span.display_size, [25, 45]);
    }

    #[test]
    fn sidebar_replays_only_list_ink_and_appends_display_rows() {
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(32.), px(16.)));
        let sidebar = Bounds::new(point(px(0.), px(8.)), size(px(12.), px(8.)));
        let body = Bounds::new(point(px(16.), px(8.)), size(px(16.), px(8.)));
        let mut scene = Scene::default();
        let barrier = |tag| marker(viewport, 1., tag);
        for q in [barrier(FOREGROUND_BEGIN), barrier(SIDEBAR_BEGIN), fill(sidebar, gpui::red()),
            barrier(SIDEBAR_END), fill(sidebar, gpui::blue()), barrier(TOPBAR_BEGIN),
            barrier(BEGIN), fill(body, gpui::white()), barrier(END), barrier(TOPBAR_END), barrier(FOREGROUND_END)] {
            scene.insert_primitive(Quad {
                order: 0, bounds: q.bounds.scale(1.), content_mask: ContentMask { bounds: viewport.scale(1.) },
                background: q.background, border_color: q.border_color, corner_radii: q.corner_radii.scale(1.),
                border_widths: q.border_widths.scale(1.), border_style: q.border_style,
            });
        }
        scene.finish();
        for mask in [8u32, 15] {
            let mut span = None;
            for (owner, bounds) in [(0, body), (3102, viewport), (TOPBAR_OWNER, body), (SIDEBAR_OWNER, sidebar)] {
                let mut crop = GlassCrop::geometry(bounds, 1., [32, 16], false, owner).unwrap();
                if mask & crop.band() == 0 { continue; }
                crop.barriers = crop.barriers(&scene).unwrap();
                assert!(crop.has_ink(&scene, crop.barriers, false));
                GlassSpan::admit(&mut span, crop, 16, 128, |_, bytes| {
                    if owner == SIDEBAR_OWNER {
                        assert_eq!(bytes, if mask == 8 { 12 * 8 * 8 } else { 32 * (32 + 40) * 8 });
                    }
                    true
                }).unwrap();
            }
            let span = span.unwrap();
            assert_eq!(span.bands(), mask);
            let list = span.crops[3].as_ref().unwrap();
            assert_eq!(list.barriers, [1, 3]);
            assert_eq!(list.params.atlas_y, if mask == 8 { 0 } else { 32 });
            let plan: Vec<_> = replay_batches(&scene, list.barriers, [None, None, None, Some(list.rect())], None).collect();
            assert!(matches!(plan.as_slice(), [(PrimitiveBatch::Quads(r), 8)] if r == &(2..3)));
            assert!(span.events().contains(&(3, 3, true)));
        }
        assert_eq!(composited_segments(&scene, [0, 10], 3).unwrap(), vec![
            ([0, 1], 0), ([1, 3], 1), ([3, 5], 0), ([5, 6], 2), ([6, 8], 3), ([8, 9], 2), ([9, 10], 0),
        ]);
        // Leave only the blue panel label at the same position, past the end.
        scene.quads[2].background = Hsla::default().into();
        let list = GlassCrop::geometry(sidebar, 1., [32, 16], false, SIDEBAR_OWNER).unwrap();
        assert!(!list.has_ink(&scene, list.barriers(&scene).unwrap(), false));
    }

    #[test]
    fn coverage_digits_preserve_other_sources_sharp_ink() {
        for lower in 0..=4u32 {
            for topbar in 0..=4u32 {
                for foreground in 0..=4u32 {
                    let owner = 3355.0 + (lower + 5 * topbar + 25 * foreground) as f32 / 256.0;
                    let packed = (256.0 * owner.fract()).round() as u32;
                    for (divisor, expected) in [(1, lower), (5, topbar), (25, foreground)] {
                        assert_eq!((packed / divisor) % 5, expected);
                    }
                }
            }
        }
        let shader = include_str!("transcript_glass.wgsl");
        assert!(shader.contains("params.source_band"));
        assert!(shader.contains("if count == 0u { discard; }"));
        assert!(!shader.contains("2.0 * fract(owner)"));
    }

    #[test]
    fn topbar_crop_uses_half_open_pixel_centers() {
        let top = Bounds::new(point(px(8.4), px(4.2)), size(px(8.), px(8.)));
        let crop = GlassCrop::geometry(top, 1.25, [100, 100], false, TOPBAR_OWNER).unwrap();
        // x spans [10.5,20.5): include pixel 10 and exclude pixel 20.
        assert_eq!(crop.rect(), [10, 5, 10, 10]);
        assert_eq!(center_bound(10.5), 10.);
        assert_eq!(center_bound(10.500_001), 11.);
    }

    #[test]
    fn topbar_local_crop_uses_own_barriers_with_narrow_composer_scope() {
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(640.)));
        let top = Bounds::new(point(px(200.4), px(0.)), size(px(599.6), px(91. + 16.)));
        let lower = Bounds::new(point(px(264.), px(465.)), size(px(441.), px(128.)));
        let mut bar = GlassCrop::geometry(top, 1.25, [1000, 800], false, TOPBAR_OWNER).unwrap();
        let composer = GlassCrop::geometry(lower, 1.25, [1000, 800], false, 0).unwrap();
        assert_eq!(bar.rect(), [250, 0, 750, 134]);
        assert!(composer.disjoint(&bar));
        let atlas = ReplayAtlas::new(Some(composer.size()), Some(bar.size())).unwrap();
        assert_eq!(atlas.size, [750, composer.rect()[3] + 134]);
        assert_eq!(atlas.bytes, 750 * u64::from(atlas.size[1]) * 16);
        bar.place_at(atlas.topbar_y.unwrap());
        assert_eq!(bar.params.atlas_y, composer.rect()[3]);

        let quad = |q: PaintQuad| Quad {
            order: 0, bounds: q.bounds.scale(1.25), content_mask: ContentMask { bounds: viewport.scale(1.25) },
            background: q.background, border_color: q.border_color, corner_radii: q.corner_radii.scale(1.25),
            border_widths: q.border_widths.scale(1.25), border_style: q.border_style,
        };
        for shared in [false, true] {
            let mut scene = Scene::default();
            let marker_bounds = if shared { lower.union(&top) } else { lower };
            for q in [marker(top, 1.25, TOPBAR_BEGIN), marker(marker_bounds, 1.25, BEGIN),
                fill(top, gpui::blue()), fill(lower, gpui::blue()), marker(marker_bounds, 1.25, END),
                marker(top, 1.25, TOPBAR_END), fill(top, gpui::red())] {
                scene.insert_primitive(quad(q));
            }
            scene.finish();
            let barriers = composer.barriers(&scene).unwrap();
            assert_eq!(barriers.into_iter().all(|i| bar.covers(&scene.quads[i])), shared);
            {
                let own = bar.barriers(&scene).unwrap();
                assert!(own[0] < barriers[0] && barriers[1] < own[1]);
                assert!(bar.has_ink(&scene, own, false));
                assert!(source_batches(&scene, own).all(|batch| match batch {
                    PrimitiveBatch::Quads(r) => scene.quads[r].iter().all(|q| q.background.as_solid() != Some(gpui::red())),
                    _ => true,
                }));
                assert!(composer.has_ink(&scene, barriers, false));
                assert!(source_batches(&scene, barriers).all(|batch| matches!(batch, PrimitiveBatch::Quads(r)
                    if scene.quads[r.clone()].iter().all(|q| q.background.as_solid() == Some(gpui::blue())))));
            }
        }
    }

    #[test]
    fn popup_span_uses_only_its_own_barriers_and_excludes_popup_ink() {
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(40.), px(40.)));
        let popup = Bounds::new(point(px(8.2), px(8.4)), size(px(20.), px(12.)));
        let crop = GlassCrop::geometry(popup, 1.25, [50, 50], false, 3102).unwrap();
        assert_eq!(crop.rect(), [10, 10, 26, 16]);
        assert_eq!(local_bytes(crop.size()), Some(26 * 16 * 16));
        let quad = |q: PaintQuad, clip: Bounds<Pixels>| Quad {
            order: 0,
            bounds: q.bounds.scale(1.25),
            content_mask: ContentMask { bounds: clip.scale(1.25) },
            background: q.background,
            border_color: q.border_color,
            corner_radii: q.corner_radii.scale(1.25),
            border_widths: q.border_widths.scale(1.25),
            border_style: q.border_style,
        };
        for (end_clip, add_end, admitted) in [(viewport, true, true), (viewport, false, false), (popup, true, true)] {
            let mut scene = Scene::default();
            for q in [marker(popup, 1.25, FOREGROUND_BEGIN), marker(popup, 1.25, BEGIN),
                fill(popup, gpui::blue()), marker(popup, 1.25, END)] {
                scene.insert_primitive(quad(q, viewport));
            }
            if add_end { scene.insert_primitive(quad(marker(popup, 1.25, FOREGROUND_END), end_clip)); }
            scene.insert_primitive(quad(fill(popup, gpui::red()), viewport));
            scene.finish();
            let barriers = crop.barriers(&scene);
            assert_eq!(barriers.is_some(), admitted);
            if let Some(barriers) = barriers {
                assert_eq!(barriers, [0, 4]);
                let batches: Vec<_> = source_batches(&scene, barriers).collect();
                assert!(matches!(batches.as_slice(), [PrimitiveBatch::Quads(range)] if range == &(1..4)));
                assert!(crop.has_ink(&scene, barriers, false));
            }
        }
        let whole = GlassCrop::geometry(viewport, 1.25, [50, 50], false, 0).unwrap();
        assert_eq!(whole.rect(), [0, 0, 50, 50]);
        let narrow = Bounds::new(popup.origin, size(popup.size.width - px(1.), popup.size.height));
        assert!(!crop.covers(&quad(marker(popup, 1.25, FOREGROUND_END), narrow)), "a genuinely missing receiver strip still rejects the span");
        // The former 16 MiB software cap no longer clips popup donors.
        let large = Bounds::new(point(px(1.), px(1.)), size(px(1025.), px(1025.)));
        assert_eq!(GlassCrop::geometry(large, 1., [1200, 1200], false, 3102).unwrap().rect(), [1, 1, 1025, 1025]);
    }

    #[test]
    fn source_replay_keeps_only_batches_between_real_scene_markers() {
        let glass = TranscriptGlass {
            bounds: Bounds::new(point(px(8.), px(8.)), size(px(20.), px(12.))),
            chamfer: px(4.),
        };
        let crop = GlassCrop::geometry(glass.bounds, 1., [40, 40], false, 0).unwrap();
        assert_eq!(crop.rect(), [8, 8, 20, 12]);
        assert_eq!(local_bytes(crop.size()), Some(20 * 12 * 16));
        let content_mask = ContentMask {
            bounds: Bounds::new(point(px(0.), px(0.)), size(px(40.), px(40.))).scale(1.),
        };
        let quad = |q: PaintQuad| Quad {
            order: 0,
            bounds: q.bounds.scale(1.),
            content_mask: content_mask.clone(),
            background: q.background,
            border_color: q.border_color,
            corner_radii: q.corner_radii.scale(1.),
            border_widths: q.border_widths.scale(1.),
            border_style: q.border_style,
        };
        for mixed in [false, true] {
            let mut scene = Scene::default();
            scene.insert_primitive(quad(fill(glass.bounds, gpui::red())));
            scene.insert_primitive(quad(marker(glass.bounds, 1., BEGIN)));
            scene.insert_primitive(quad(fill(glass.bounds, gpui::blue())));
            if mixed {
                scene.insert_primitive(Underline {
                    order: 0,
                    pad: 0,
                    bounds: glass.bounds.scale(1.),
                    content_mask: content_mask.clone(),
                    color: gpui::blue(),
                    thickness: ScaledPixels(1.),
                    wavy: false.into(),
                });
            }
            scene.insert_primitive(quad(marker(glass.bounds, 1., END)));
            scene.insert_primitive(quad(fill(glass.bounds, gpui::red())));
            scene.finish();

            let barriers = crop.barriers(&scene).unwrap();
            assert_eq!(barriers, [1, 3]);
            assert_eq!(scene.batches().count(), if mixed { 3 } else { 1 });
            let mut batches = source_batches(&scene, barriers);
            assert!(matches!(batches.next(), Some(PrimitiveBatch::Quads(r)) if r == (2..3)));
            if mixed {
                assert!(matches!(batches.next(), Some(PrimitiveBatch::Underlines(r)) if r == (0..1)));
            }
            assert!(batches.next().is_none());
            // The same ordered source can occupy any independent atlas band;
            // its replay plan writes only its own physical crop.
            for slot in 0..REPLAY_SLOTS {
                let mut scissors = [None; REPLAY_SLOTS];
                scissors[slot] = Some(crop.rect());
                let plan: Vec<_> = replay_batches(&scene, barriers, scissors, None).collect();
                assert_eq!(plan.len(), if mixed { 2 } else { 1 });
                assert!(plan.iter().all(|(_, mask)| *mask == 1 << slot));
            }
        }
    }
}
