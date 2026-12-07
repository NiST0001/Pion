//! Ordered GPUI source capture and local removal of the covered sharp span.
use bytemuck::{Pod, Zeroable};
use gpui::{
    Bounds, Hsla, PaintQuad, Pixels, PrimitiveBatch, Quad, ScaledPixels, Scene, TransformationMatrix, Window, fill, px,
};
use std::rc::Rc;

#[path = "transcript_replay.rs"]
mod replay;
pub(crate) use replay::replay_batches;
use replay::source_batches;

const BEGIN: Hsla = Hsla {
    h: 0.137201,
    s: 0.795417,
    l: 0.327108,
    a: 0.,
};
const END: Hsla = Hsla {
    h: 0.637201,
    ..BEGIN
};
const FOREGROUND_BEGIN: Hsla = Hsla { h: 0.237201, ..BEGIN };
const FOREGROUND_END: Hsla = Hsla { h: 0.737201, ..BEGIN };
const TOPBAR_BEGIN: Hsla = Hsla { h: 0.337201, ..BEGIN };
const TOPBAR_END: Hsla = Hsla { h: 0.837201, ..BEGIN };
pub(crate) const TOPBAR_OWNER: u32 = 3003;
const MAX_SCRATCH_BYTES: u64 = 16 * 1024 * 1024;
// Two 4 B/px display snapshots and one 8 B/px host linear source crop.
const CROP_BYTES_PER_PIXEL: u64 = 16;

thread_local! {
    static TOPBAR_BODY: std::cell::Cell<Option<(*const Window, Bounds<Pixels>)>> = const { std::cell::Cell::new(None) };
}

/// During this body's paint only, let its existing Composer barriers cover
/// the second crop as well. Spatially disjoint quads may share a Scene order;
/// a marker covering both crops gives GPUI an actual ordering dependency.
pub fn paint_topbar_glass_body<R>(window: &mut Window, bounds: Bounds<Pixels>, paint: impl FnOnce(&mut Window) -> R) -> R {
    struct Restore(Option<(*const Window, Bounds<Pixels>)>);
    impl Drop for Restore {
        fn drop(&mut self) { TOPBAR_BODY.with(|slot| slot.set(self.0)); }
    }
    paint_topbar_glass_barrier(window, bounds, false);
    let restore = Restore(TOPBAR_BODY.with(|slot| slot.replace(Some((window as *const Window, bounds)))));
    let result = paint(window);
    drop(restore);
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
    let bounds = TOPBAR_BODY.with(|slot| slot.get())
        .filter(|(owner, bar)| std::ptr::eq(*owner, &*window)
            && !bar.intersect(&window.content_mask().bounds).is_empty())
        .map_or(bounds, |(_, bar)| bounds.union(&bar));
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
    _pad: [u32; 3],
}

// Independent of the Raytrace Frost arrays: GPUI still binds two 2D snapshots.
const _: () = assert!(size_of::<Params>() == 32);

/// Admission for this exact finished scene. Indices refer to its sorted quad array.
pub(crate) struct GlassSpan {
    pub crop: GlassCrop,
    pub topbar: Option<GlassCrop>,
    pub barriers: [usize; 2],
    pub attempted: bool,
    pub replay_outline: Option<[u8; crate::text_outline::PARAMS_SIZE]>,
    pub owner: Option<GlassOwner>,
}

impl GlassSpan {
    pub(crate) fn crops(&self) -> impl Iterator<Item = &GlassCrop> {
        std::iter::once(&self.crop).chain(self.topbar.iter())
    }

    pub(crate) fn atlas_extent(&self) -> wgpu::Extent3d {
        let [width, height] = self.crop.atlas_size(self.topbar.as_ref());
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
        if w == 0 || h == 0 || [w, h] == target
            || u64::from(w) * u64::from(h) > MAX_SCRATCH_BYTES / CROP_BYTES_PER_PIXEL
        {
            return None;
        }
        Some(Self {
            params: Params {
                crop_origin,
                encode_srgb: u32::from(encode_srgb),
                foreground_id,
                atlas_y: 0,
                _pad: [0; 3],
            },
            extent: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        })
    }

    fn atlas_size(&self, second: Option<&Self>) -> [u32; 2] {
        [second.map_or(self.extent.width, |s| self.extent.width.max(s.extent.width)),
            self.extent.height + second.map_or(0, |s| s.extent.height)]
    }

    pub(crate) fn bytes_with(&self, second: Option<&Self>) -> Option<u64> {
        let [w, h] = self.atlas_size(second);
        let bytes = u64::from(w) * u64::from(h) * CROP_BYTES_PER_PIXEL;
        (bytes <= MAX_SCRATCH_BYTES).then_some(bytes)
    }

    pub(crate) fn is_composer(&self) -> bool { self.params.foreground_id == 0 }

    pub(crate) fn place_after(&mut self, first: &Self) {
        self.params.atlas_y = first.extent.height;
    }

    pub(crate) fn disjoint(&self, other: &Self) -> bool {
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
        let glyph = |bounds: Bounds<ScaledPixels>, mask, transform, tile: gpui::AtlasTile| {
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
                p.color.a > 0. && hit(p.bounds, p.content_mask.bounds)
            }),
            // Transform and outline/title extension can exceed sprite bounds.
            PrimitiveBatch::MonochromeSprites { range, .. } => scene.monochrome_sprites[range].iter().any(|p| {
                p.color.a > 0. && glyph(p.bounds, p.content_mask.bounds, p.transformation, p.tile)
            }),
            PrimitiveBatch::SubpixelSprites { range, .. } => scene.subpixel_sprites[range].iter().any(|p| {
                p.color.a > 0. && glyph(p.bounds, p.content_mask.bounds, p.transformation, p.tile)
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
        l <= x as f32 && t <= y as f32 && r >= (x + self.extent.width) as f32 && b >= (y + self.extent.height) as f32
    }
}

fn center_bound(edge: f32) -> f32 { (f64::from(edge) - 0.5).ceil() as f32 }

pub(crate) struct GlassGpu {
    pipeline: wgpu::RenderPipeline,
    before: wgpu::Texture,
    after: wgpu::Texture,
    params: [wgpu::Buffer; 2],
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
    ) -> (Rc<Self>, [Option<wgpu::BindGroup>; 2]) {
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
        let mut groups = [None, None];
        // Two fixed parameter slots, one pair of snapshot textures. The views
        // that carry ownership are bound to this frame only.
        for (index, crop) in span.crops().enumerate() {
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
mod tests {
    use super::*;
    use gpui::{ContentMask, Underline, point, size};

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
    fn topbar_local_crop_full_height_shares_barriers_without_capturing_sharp_chrome() {
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(640.)));
        let top = Bounds::new(point(px(200.4), px(0.)), size(px(599.6), px(91. + 16.)));
        let lower = Bounds::new(point(px(264.), px(465.)), size(px(441.), px(128.)));
        let mut bar = GlassCrop::geometry(top, 1.25, [1000, 800], false, TOPBAR_OWNER).unwrap();
        let composer = GlassCrop::geometry(lower, 1.25, [1000, 800], false, 0).unwrap();
        assert_eq!(bar.rect(), [250, 0, 750, 134]);
        assert!(composer.disjoint(&bar));
        let atlas = composer.atlas_size(Some(&bar));
        assert_eq!(atlas, [750, composer.rect()[3] + 134]);
        assert_eq!(composer.bytes_with(Some(&bar)), Some(u64::from(atlas[0]) * u64::from(atlas[1]) * 16));
        bar.place_after(&composer);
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
            if shared {
                let own = bar.barriers(&scene).unwrap();
                assert!(own[0] < barriers[0] && barriers[1] < own[1]);
                assert!(bar.has_ink(&scene, barriers, false));
                assert!(composer.has_ink(&scene, barriers, false));
                assert!(source_batches(&scene, barriers).all(|batch| matches!(batch, PrimitiveBatch::Quads(r)
                    if scene.quads[r].iter().all(|q| q.background.as_solid() == Some(gpui::blue())))));
            }
        }
    }

    #[test]
    fn popup_span_uses_only_its_own_barriers_and_excludes_popup_ink() {
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(40.), px(40.)));
        let popup = Bounds::new(point(px(8.2), px(8.4)), size(px(20.), px(12.)));
        let crop = GlassCrop::geometry(popup, 1.25, [50, 50], false, 3102).unwrap();
        assert_eq!(crop.rect(), [10, 10, 26, 16]);
        assert_eq!(crop.bytes_with(None), Some(26 * 16 * 16));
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
        for (end_clip, add_end, admitted) in [(viewport, true, true), (viewport, false, false), (popup, true, false)] {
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
        let oversized = Bounds::new(point(px(1.), px(1.)), size(px(1025.), px(1025.)));
        assert!(GlassCrop::geometry(oversized, 1., [1200, 1200], false, 3102).is_none());
    }

    #[test]
    fn source_replay_keeps_only_batches_between_real_scene_markers() {
        let glass = TranscriptGlass {
            bounds: Bounds::new(point(px(8.), px(8.)), size(px(20.), px(12.))),
            chamfer: px(4.),
        };
        let crop = GlassCrop::geometry(glass.bounds, 1., [40, 40], false, 0).unwrap();
        assert_eq!(crop.rect(), [8, 8, 20, 12]);
        assert_eq!(crop.bytes_with(None), Some(20 * 12 * 16));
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
        }
    }
}
