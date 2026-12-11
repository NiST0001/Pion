//! Deterministic screen-space lens and its display resolve.
use super::*;
use crate::gpu_types::GpuMaterial;
use std::num::NonZeroU64;

#[path = "layered_source_alpha.rs"]
mod source_alpha;
use source_alpha::pipeline as opaque_source_pipeline;

const LIGHT_SUPPORT: &str = include_str!("shaders/light_support.wgsl");
const UI_MATERIAL: &str = include_str!("shaders/ui_material.wgsl");
const LENS_AREA: &str = include_str!("shaders/lens_area.wgsl");
const LENS_ENTRY: &str = "lens_main";
// The first vec4<u32> retains surface index, two reserved lanes, and media mode.
// Three crop vec4s, [x, y, width, height] in render pixels; zeros disable each crop.
pub(super) const LENS_COMPOSER_CROP_OFFSET: u64 = 16;
pub(super) const LENS_TOPBAR_CROP_OFFSET: u64 = LENS_COMPOSER_CROP_OFFSET + 16;
pub(super) const LENS_FOREGROUND_CROP_OFFSET: u64 = LENS_TOPBAR_CROP_OFFSET + 16;
pub(super) const LENS_COMPOSER_CLIP_OFFSET: u64 = LENS_FOREGROUND_CROP_OFFSET + 16;
pub(super) const LENS_INPUT_SIZE: u64 = LENS_COMPOSER_CLIP_OFFSET + 16;
const STYLE_SIZE: u64 = std::mem::size_of::<GpuUiStyle>() as u64;
const UI_MATERIAL_SIZE: u64 = std::mem::size_of::<GpuUiMaterial>() as u64;
const UI_LIGHT_STRIDE: u64 = std::mem::size_of::<GpuUiLight>() as u64;
const FROST_SOURCE: &str = include_str!("shaders/lens_frost.wgsl");
const FROST_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
// Half-resolution start, then enough levels to bracket sigma=32 framebuffer px.
const FROST_MAX_LEVELS: u32 = 6;

const SCREEN: &str = include_str!(concat!(env!("OUT_DIR"), "/lens_screen.wgsl"));
const SCREEN_REFLECTIONS_OVERRIDE: &str = "LENS_GLASS_REFLECTIONS";
#[cfg(test)]
pub(super) fn source() -> String { SCREEN.to_owned() }

pub(super) fn resolve_source() -> String {
    [
        LIGHT_SUPPORT,
        UI_MATERIAL,
        LENS_AREA,
        include_str!("shaders/lens_geometry.wgsl"),
        include_str!("shaders/lens_mount.wgsl"),
        include_str!("shaders/chat_geometry.wgsl"),
        include_str!("shaders/lens_direct_visibility.wgsl"),
        include_str!("shaders/lens_core.wgsl"),
        include_str!("shaders/resolve.wgsl"),
    ]
    .join("\n")
}

/// Only settings consumed by lens compilation. Resolve and device limits are shared separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LensRecipeKey {
    glass_reflections: bool,
}

impl From<RenderOptions> for LensRecipeKey {
    fn from(options: RenderOptions) -> Self {
        Self {
            glass_reflections: options.glass_reflections,
        }
    }
}

impl LensRecipeKey {
    pub(super) fn opposite(self) -> Self {
        Self { glass_reflections: !self.glass_reflections, ..self }
    }
}

pub(super) struct LensResolve {
    format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

#[derive(Clone)]
pub(super) struct LensPipelines {
    pub(super) compute: wgpu::ComputePipeline,
    pub(super) resolve: wgpu::RenderPipeline,
    pub(super) capture: wgpu::RenderPipeline,
    pub(super) opaque_source: wgpu::RenderPipeline,
    pub(super) layered_resolve: wgpu::RenderPipeline,
    format: wgpu::TextureFormat,
    optical_layout: wgpu::BindGroupLayout,
    resolve_layout: wgpu::BindGroupLayout,
}

fn buffer_entry(
    binding: u32,
    stage: wgpu::ShaderStages,
    ty: wgpu::BufferBindingType,
    size: u64,
) -> wgpu::BindGroupLayoutEntry {
    entry(
        binding,
        stage,
        wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: NonZeroU64::new(size),
        },
    )
}

fn frost_texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    entry(binding, wgpu::ShaderStages::COMPUTE, wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Float { filterable: true },
        view_dimension: wgpu::TextureViewDimension::D2Array,
        multisampled: false,
    })
}

fn frost_image_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    entry(binding, wgpu::ShaderStages::COMPUTE, wgpu::BindingType::StorageTexture {
        access: wgpu::StorageTextureAccess::WriteOnly,
        format: FROST_FORMAT,
        view_dimension: wgpu::TextureViewDimension::D2Array,
    })
}

fn frost_sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    entry(binding, wgpu::ShaderStages::COMPUTE,
        wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering))
}

pub(super) struct FrostPipelines {
    seed: wgpu::ComputePipeline,
    seed_replay: wgpu::ComputePipeline,
    reduce: wgpu::ComputePipeline,
    seed_layout: wgpu::BindGroupLayout,
    reduce_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

impl FrostPipelines {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let c = wgpu::ShaderStages::COMPUTE;
        let seed_layout = layout(device, vec![uniform_entry(c),
            buffer_entry(1, c, wgpu::BufferBindingType::Uniform, LENS_INPUT_SIZE),
            texture_entry(2, c), frost_image_entry(3), texture_entry(4, c)]);
        let reduce_layout = layout(device, vec![frost_image_entry(3),
            frost_texture_entry(5), frost_sampler_entry(7)]);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lens frost sources"),
            source: wgpu::ShaderSource::Wgsl(FROST_SOURCE.into()),
        });
        let seed = compute_pipeline(device, &seed_layout, &module, "frost_seed");
        let replay_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lens frost replay seed"), bind_group_layouts: &[Some(&seed_layout)], immediate_size: 0,
        });
        let seed_replay = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("lens frost replay seed"), layout: Some(&replay_layout), module: &module,
            entry_point: Some("frost_seed"), cache: None,
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[("FROST_REPLAY_SOURCE", 1.0)], ..Default::default()
            },
        });
        let reduce = compute_pipeline(device, &reduce_layout, &module, "frost_reduce");
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("lens frost linear clamp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            // Screen Frost blends levels in one tap; reduction samples
            // level 0 of a one-mip view.
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        Self { seed, seed_replay, reduce, seed_layout, reduce_layout, sampler }
    }
}

type FrostSize = (u32, u32);

fn frost_sizes(size: FrostSize) -> impl Iterator<Item = FrostSize> {
    let base = (size.0.div_ceil(2), size.1.div_ceil(2));
    let levels = (u32::BITS - base.0.max(base.1).leading_zeros()).min(FROST_MAX_LEVELS);
    (0..levels).map(move |level| ((base.0 >> level).max(1), (base.1 >> level).max(1)))
}

pub(super) struct FrostFrame {
    pub(super) source: wgpu::BindGroup,
    backdrop: wgpu::TextureView,
    sampler: wgpu::Sampler,
    seed_output: wgpu::TextureView,
    base_size: FrostSize,
    layers: u32,
    replay_source: bool,
    reductions: Vec<(FrostSize, wgpu::BindGroup)>,
}

impl FrostFrame {
    /// Logical bytes in the single backdrop mip chain, excluding driver padding.
    pub(super) fn byte_size(size: FrostSize) -> Option<u64> {
        if size.0 == 0 || size.1 == 0 { return Some(0); }
        let stride = u64::from(FROST_FORMAT.block_copy_size(None).expect("frost format is uncompressed"));
        frost_sizes(size).try_fold(0u64, |total, (w, h)| {
            let bytes = (u64::from(w) * u64::from(h)).checked_mul(stride)?;
            total.checked_add(bytes)
        })
    }

    pub(super) fn new(device: &wgpu::Device, p: &FrostPipelines, size: FrostSize,
        uniform: &wgpu::Buffer, lens_input_uniform: &wgpu::Buffer, background_view: &wgpu::TextureView,
    ) -> Self {
        Self::new_source(device, p, size, uniform, lens_input_uniform, background_view, background_view, 1, false)
    }

    /// Each layer has the wallpaper grid and mip count. Only the seed reads the
    /// bounded replay atlas; per-layer dispatch extends that band's crop with wallpaper.
    pub(super) fn new_with_replay(device: &wgpu::Device, p: &FrostPipelines, size: FrostSize,
        uniform: &wgpu::Buffer, lens_input_uniform: &wgpu::Buffer, background_view: &wgpu::TextureView,
        crop_view: &wgpu::TextureView, layers: u32,
    ) -> Self {
        Self::new_source(device, p, size, uniform, lens_input_uniform, background_view, crop_view, layers, true)
    }

    fn new_source(device: &wgpu::Device, p: &FrostPipelines, size: FrostSize,
        uniform: &wgpu::Buffer, lens_input_uniform: &wgpu::Buffer, background_view: &wgpu::TextureView,
        crop_view: &wgpu::TextureView, layers: u32, replay_source: bool,
    ) -> Self {
        use wgpu::BindingResource::{Sampler, TextureView};
        assert!(size.0 > 0 && size.1 > 0 && (1..=3).contains(&layers));
        let sizes: Vec<_> = frost_sizes(size).collect();
        let base_size = sizes[0];
        let backdrop = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lens frost linear backdrop"),
            size: wgpu::Extent3d { width: base_size.0, height: base_size.1, depth_or_array_layers: layers },
            mip_level_count: sizes.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FROST_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
        });
        let view = |base_mip_level, mip_level_count| backdrop.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array), base_mip_level, mip_level_count,
            ..Default::default()
        });
        let seed_output = view(0, Some(1));
        let source = Self::bind_source(device, p, uniform, lens_input_uniform, background_view, &seed_output, crop_view);
        let reductions = sizes.iter().copied().enumerate().skip(1).map(|(level, size)| {
            let level = level as u32;
            let output = view(level, Some(1));
            let input = view(level - 1, Some(1));
            let entries = [
                (3, TextureView(&output)),
                (5, TextureView(&input)),
                (7, Sampler(&p.sampler)),
            ].map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource });
            (size, device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lens frost reduction"), layout: &p.reduce_layout, entries: &entries,
            }))
        }).collect();
        Self { source, backdrop: view(0, None), sampler: p.sampler.clone(), seed_output, base_size, layers, replay_source, reductions }
    }

    pub(super) fn layers(&self) -> u32 { self.layers }

    fn bind_source(device: &wgpu::Device, p: &FrostPipelines, uniform: &wgpu::Buffer,
        lens_input_uniform: &wgpu::Buffer, background_view: &wgpu::TextureView,
        output: &wgpu::TextureView, composer_view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        use wgpu::BindingResource::{Buffer, TextureView};
        bind(device, &p.seed_layout, vec![uniform.as_entire_binding(),
            Buffer(wgpu::BufferBinding { buffer: lens_input_uniform, offset: 0, size: NonZeroU64::new(LENS_INPUT_SIZE) }),
            TextureView(background_view), TextureView(output), TextureView(composer_view)])
    }

    pub(super) fn source_group(&self, device: &wgpu::Device, p: &FrostPipelines,
        uniform: &wgpu::Buffer, lens_input_uniform: &wgpu::Buffer, background_view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        self.source_group_with_replay(device, p, uniform, lens_input_uniform, background_view, background_view)
    }

    /// Rebind a replacement crop without reallocating the pyramid at the same render size.
    pub(super) fn source_group_with_replay(&self, device: &wgpu::Device, p: &FrostPipelines,
        uniform: &wgpu::Buffer, lens_input_uniform: &wgpu::Buffer, background_view: &wgpu::TextureView,
        crop_view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        Self::bind_source(device, p, uniform, lens_input_uniform, background_view, &self.seed_output, crop_view)
    }

    pub(super) fn encode(&self, encoder: &mut wgpu::CommandEncoder, p: &FrostPipelines,
        writes: Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) {
        // One interval covers seed through the final reduction (or just seed for one mip).
        // Each pass reads the previous mip and writes a disjoint subresource.
        let seed_writes = writes.as_ref().map(|writes| wgpu::ComputePassTimestampWrites {
            query_set: writes.query_set,
            beginning_of_pass_write_index: writes.beginning_of_pass_write_index,
            end_of_pass_write_index: if self.reductions.is_empty() { writes.end_of_pass_write_index } else { None },
        });
        let mut seed = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("lens frost seed"), timestamp_writes: seed_writes,
        });
        seed.set_pipeline(if self.replay_source { &p.seed_replay } else { &p.seed });
        seed.set_bind_group(0, &self.source, &[]);
        seed.dispatch_workgroups(self.base_size.0.div_ceil(8), self.base_size.1.div_ceil(4), self.layers);
        drop(seed);
        for (i, &(size, ref group)) in self.reductions.iter().enumerate() {
            let end_writes = if i + 1 == self.reductions.len() {
                writes.as_ref().map(|writes| wgpu::ComputePassTimestampWrites {
                    query_set: writes.query_set,
                    beginning_of_pass_write_index: None,
                    end_of_pass_write_index: writes.end_of_pass_write_index,
                })
            } else { None };
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("lens frost reduction"), timestamp_writes: end_writes,
            });
            pass.set_pipeline(&p.reduce);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), self.layers);
        }
    }
}

impl LensPipelines {
    pub(super) fn new(device: &wgpu::Device, format: wgpu::TextureFormat, options: RenderOptions) -> Self {
        Self::create_optics(device, options.into(), Self::create_resolve(device, format))
    }

    pub(super) fn with_reflection_mode(&self, device: &wgpu::Device, options: RenderOptions) -> Self {
        Self::create_optics(device, options.into(), self.share_resolve())
    }

    pub(super) fn share_resolve(&self) -> LensResolve {
        // Direct sight, coating, and display filtering use the same resolve.
        LensResolve { format: self.format, pipeline: self.resolve.clone(), layout: self.resolve_layout.clone() }
    }

    pub(super) fn create_optics(device: &wgpu::Device, key: LensRecipeKey, resolve: LensResolve) -> Self {
        let LensRecipeKey { glass_reflections } = key;
        let LensResolve { format, pipeline: resolve, layout: resolve_layout } = resolve;
        let c = wgpu::ShaderStages::COMPUTE;
        let read = wgpu::BufferBindingType::Storage { read_only: true };
        let uniform = wgpu::BufferBindingType::Uniform;
        let optical_entries = vec![
            buffer_entry(0, c, uniform, chat_glass::ChatGlass::UNIFORM_SIZE),
            buffer_entry(1, c, read, std::mem::size_of::<GpuPrimitive>() as u64),
            buffer_entry(2, c, read, std::mem::size_of::<GpuMaterial>() as u64),
            texture_entry(3, c),
            image_entry(4, wgpu::TextureFormat::Rgba16Float),
            image_entry(5, wgpu::TextureFormat::Rgba16Float),
            image_entry(6, wgpu::TextureFormat::Rgba32Float),
            frost_texture_entry(7),
            texture_entry(8, c),
            frost_sampler_entry(9),
            frost_texture_entry(10),
            buffer_entry(14, c, uniform, LENS_INPUT_SIZE),
            buffer_entry(15, c, uniform, UI_MATERIAL_SIZE),
            buffer_entry(17, c, read, UI_LIGHT_STRIDE),
            buffer_entry(18, c, uniform, STYLE_SIZE),
            texture_entry(19, c),
        ];
        let optical_layout = layout(device, optical_entries);
        let lens_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(if glass_reflections { "lens preview optics" } else { "lens preview transmission" }),
            source: wgpu::ShaderSource::Wgsl(SCREEN.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(LENS_ENTRY), bind_group_layouts: &[Some(&optical_layout)], immediate_size: 0,
        });
        let reflections = [(SCREEN_REFLECTIONS_OVERRIDE, f64::from(u32::from(glass_reflections)))];
        let compute = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(LENS_ENTRY), layout: Some(&pipeline_layout), module: &lens_module,
            entry_point: Some(LENS_ENTRY), cache: None,
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &reflections,
                ..Default::default()
            },
        });
        let capture = Self::create_resolve_mode(device, wgpu::TextureFormat::Rgba16Float, 1).pipeline;
        let layered_resolve = Self::create_resolve_mode(device, format, 2).pipeline;
        let opaque_source = opaque_source_pipeline(device);
        Self { compute, resolve, capture, opaque_source, layered_resolve, format, optical_layout, resolve_layout }
    }

    fn create_resolve(device: &wgpu::Device, format: wgpu::TextureFormat) -> LensResolve {
        Self::create_resolve_mode(device, format, 0)
    }

    fn create_resolve_mode(device: &wgpu::Device, format: wgpu::TextureFormat, mode: u32) -> LensResolve {
        let f = wgpu::ShaderStages::FRAGMENT;
        let read = wgpu::BufferBindingType::Storage { read_only: true };
        let uniform = wgpu::BufferBindingType::Uniform;
        let resolve_layout = layout(
            device,
            vec![
                buffer_entry(0, f, uniform, chat_glass::ChatGlass::UNIFORM_SIZE),
                texture_entry(1, f),
                texture_entry(2, f),
                texture_entry(3, f),
                buffer_entry(4, f, read, std::mem::size_of::<GpuPrimitive>() as u64),
                buffer_entry(5, f, read, std::mem::size_of::<GpuMaterial>() as u64),
                buffer_entry(14, f, uniform, LENS_INPUT_SIZE),
                buffer_entry(15, f, uniform, UI_MATERIAL_SIZE),
                buffer_entry(17, f, read, UI_LIGHT_STRIDE),
                buffer_entry(18, f, uniform, STYLE_SIZE),
            ],
        );
        let resolve_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lens preview resolve"),
            source: wgpu::ShaderSource::Wgsl(resolve_source().into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lens preview resolve"),
            bind_group_layouts: &[Some(&resolve_layout)],
            immediate_size: 0,
        });
        let resolve = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lens preview resolve"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &resolve_module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &resolve_module,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &[("LAYERED_RESOLVE_MODE", f64::from(mode))], ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        LensResolve { format, pipeline: resolve, layout: resolve_layout }
    }

    pub(super) fn optical_group(
        &self,
        device: &wgpu::Device,
        u: &wgpu::Buffer,
        buffers: &SceneBuffers,
        background: &wgpu::TextureView,
        hdr: &wgpu::TextureView,
        reflected: &wgpu::TextureView,
        guide: &wgpu::TextureView,
        lens_input: &wgpu::Buffer,
        material: &wgpu::Buffer,
        lights: &wgpu::Buffer,
        style: &wgpu::Buffer,
        frost: &FrostFrame,
    ) -> wgpu::BindGroup {
        self.optical_group_with_composer(device, u, buffers, background, hdr, reflected, guide,
            lens_input, material, lights, style, frost, background, frost)
    }

    /// The crop must be a separate texture from the optical storage outputs.
    /// Wall layer and replay layers share the render grid, mip layout and sampler.
    pub(super) fn optical_group_with_composer(
        &self,
        device: &wgpu::Device,
        u: &wgpu::Buffer,
        buffers: &SceneBuffers,
        background: &wgpu::TextureView,
        hdr: &wgpu::TextureView,
        reflected: &wgpu::TextureView,
        guide: &wgpu::TextureView,
        lens_input: &wgpu::Buffer,
        material: &wgpu::Buffer,
        lights: &wgpu::Buffer,
        style: &wgpu::Buffer,
        frost: &FrostFrame,
        composer_view: &wgpu::TextureView,
        composer_frost: &FrostFrame,
    ) -> wgpu::BindGroup {
        self.optical_group_layered(device, u, buffers, background, hdr, reflected, guide,
            lens_input, material, lights, style, frost, composer_view, composer_frost, background)
    }

    pub(super) fn optical_group_layered(&self, device: &wgpu::Device, u: &wgpu::Buffer,
        buffers: &SceneBuffers, background: &wgpu::TextureView, hdr: &wgpu::TextureView,
        reflected: &wgpu::TextureView, guide: &wgpu::TextureView, lens_input: &wgpu::Buffer,
        material: &wgpu::Buffer, lights: &wgpu::Buffer, style: &wgpu::Buffer,
        frost: &FrostFrame, composer_view: &wgpu::TextureView, composer_frost: &FrostFrame,
        previous_guide: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        use wgpu::BindingResource::{Buffer, Sampler, TextureView};
        let entries = [
            (0, u.as_entire_binding()),
            (1, buffers.primitives.as_entire_binding()),
            (2, buffers.materials.as_entire_binding()),
            (3, TextureView(background)),
            (4, TextureView(hdr)),
            (5, TextureView(reflected)),
            (6, TextureView(guide)),
            (7, TextureView(&frost.backdrop)),
            (8, TextureView(composer_view)),
            (9, Sampler(&frost.sampler)),
            (10, TextureView(&composer_frost.backdrop)),
            (
                14,
                Buffer(wgpu::BufferBinding {
                    buffer: lens_input,
                    offset: 0,
                    size: NonZeroU64::new(LENS_INPUT_SIZE),
                }),
            ),
            (15, material.as_entire_binding()),
            (17, lights.as_entire_binding()),
            (18, style.as_entire_binding()),
            (19, TextureView(previous_guide)),
        ].into_iter()
            .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource }).collect::<Vec<_>>();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lens preview optics"),
            layout: &self.optical_layout,
            entries: &entries,
        })
    }

    pub(super) fn resolve_group(
        &self,
        device: &wgpu::Device,
        u: &wgpu::Buffer,
        hdr: &wgpu::TextureView,
        guide: &wgpu::TextureView,
        reflected: &wgpu::TextureView,
        lens_input: &wgpu::Buffer,
        buffers: &SceneBuffers,
        material: &wgpu::Buffer,
        lights: &wgpu::Buffer,
        style: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        use wgpu::BindingResource::TextureView;
        let entries = [
            (0, u.as_entire_binding()),
            (1, TextureView(hdr)),
            (2, TextureView(guide)),
            (3, TextureView(reflected)),
            (4, buffers.primitives.as_entire_binding()),
            (5, buffers.materials.as_entire_binding()),
            (14, lens_input.as_entire_binding()),
            (15, material.as_entire_binding()),
            (17, lights.as_entire_binding()),
            (18, style.as_entire_binding()),
        ].map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource });
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lens preview resolve"),
            layout: &self.resolve_layout,
            entries: &entries,
        })
    }
}

#[cfg(test)]
#[path = "lens_layout_tests.rs"]
mod layout_tests;

#[cfg(test)]
#[path = "lens_screen_shader_tests.rs"]
mod screen_shader_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frost_storage_tracks_real_mips_and_wide_sizes() {
        assert_eq!(frost_sizes((19, 9)).collect::<Vec<_>>(), [(10, 5), (5, 2), (2, 1), (1, 1)]);
        assert_eq!(FrostFrame::byte_size((19, 9)), Some(63 * 8));
        assert_eq!(FrostFrame::byte_size((1, 1)), Some(8));
        assert_eq!(FrostFrame::byte_size((1, 9)), Some((5 + 2 + 1) * 8));
        assert_eq!(FrostFrame::byte_size((3840, 2160)), Some(22_112_160));
        assert_eq!(FrostFrame::byte_size((1, u32::MAX)), Some(8 * (1u64 << 31) * 63 / 32));
        assert_eq!(FrostFrame::byte_size((u32::MAX, u32::MAX)), None);
    }

    #[test]
    fn frost_source_specialization_preserves_uniform_and_dispatch() {
        assert_eq!(LENS_INPUT_SIZE, 80);
        let module = naga::front::wgsl::parse_str(FROST_SOURCE).unwrap();
        let info = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty(),
        ).validate(&module).unwrap();
        let (_, source) = module.overrides.iter().find(|(_, value)|
            value.name.as_deref() == Some("FROST_REPLAY_SOURCE")).unwrap();
        assert!(matches!(module.global_expressions[source.init.unwrap()],
            naga::Expression::Literal(naga::Literal::Bool(false))));
        for replay in [false, true] {
            let mut constants = naga::back::PipelineConstants::default();
            constants.insert("FROST_REPLAY_SOURCE".into(), if replay { 1.0 } else { 0.0 });
            let (specialized, _) = naga::back::pipeline_constants::process_overrides(
                &module, &info, Some((naga::ShaderStage::Compute, "frost_seed")), &constants,
            ).unwrap();
            let seed = specialized.entry_points.iter().find(|ep| ep.name == "frost_seed").unwrap();
            assert_eq!(seed.workgroup_size, [8, 4, 1]);
        }
    }

    #[test]
    fn lens_shaders_validate_with_only_preview_dependencies() {
        fn validate(source: &str, expected_bindings: &[u32], storage_buffers: &[u32]) -> (naga::Module, naga::valid::ModuleInfo) {
            let module = naga::front::wgsl::parse_str(source)
                .unwrap_or_else(|err| panic!("{}", err.emit_to_string(source)));
            let info = naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .unwrap();
            // Pin stage-specific resource usage as well as module declarations.
            for (i, ep) in module.entry_points.iter().enumerate() {
                let expected: &[u32] = match ep.name.as_str() {
                    "frost_seed" => &[0, 1, 2, 3, 4],
                    "frost_reduce" => &[3, 5, 7],
                    LENS_ENTRY => expected_bindings,
                    "fs_main" => &[0, 1, 2, 3, 4, 5, 14, 15, 17, 18],
                    "vs_main" => &[],
                    _ => continue,
                };
                let mut used: Vec<_> = module.global_variables.iter().filter_map(|(handle, var)| {
                    if info.get_entry_point(i)[handle].is_empty() { return None; }
                    var.binding.as_ref().map(|binding| binding.binding)
                }).collect();
                used.sort_unstable();
                assert_eq!(used.as_slice(), expected, "{}", ep.name);
            }
            let mut bindings = Vec::new();
            let mut storage = Vec::new();
            for (_, global) in module.global_variables.iter() {
                if let Some(binding) = &global.binding {
                    assert_eq!(binding.group, 0);
                    bindings.push(binding.binding);
                    if let naga::AddressSpace::Storage { access } = global.space {
                        assert_eq!(access, naga::StorageAccess::LOAD);
                        storage.push(binding.binding);
                    }
                }
            }
            bindings.sort_unstable();
            storage.sort_unstable();
            assert_eq!(bindings.as_slice(), expected_bindings);
            assert_eq!(storage.as_slice(), storage_buffers);
            for line in source.lines() {
                let code = line.split("//").next().unwrap_or_default();
                for ident in code.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
                    assert!(
                        !ident.contains("history") && !ident.contains("rng") && ident != "random",
                        "unexpected stochastic dependency: {ident}",
                    );
                }
            }
            (module, info)
        }

        use naga::ShaderStage::{Compute, Fragment, Vertex};
        let bindings = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 14, 15, 17, 18];
        let (screen, _) = validate(SCREEN, bindings, &[1, 2, 17]);
        assert_eq!(screen.entry_points.len(), 1);
        assert_eq!(screen.entry_points[0].name, LENS_ENTRY);
        assert_eq!(screen.entry_points[0].stage, Compute);
        assert_eq!(screen.overrides.len(), 1);
        let (frost, _) = validate(FROST_SOURCE, &[0, 1, 2, 3, 4, 5, 7], &[]);
        assert_eq!(frost.entry_points.len(), 2);
        for (name, workgroup_size) in [("frost_seed", [8, 4, 1]), ("frost_reduce", [8, 8, 1])] {
            assert!(frost.entry_points.iter().any(|ep|
                ep.name == name && ep.stage == Compute && ep.workgroup_size == workgroup_size));
        }
        let (resolve, _) = validate(&resolve_source(), &[0, 1, 2, 3, 4, 5, 14, 15, 17, 18], &[4, 5, 17]);
        assert_eq!(resolve.entry_points.len(), 2);
        for (name, stage) in [("vs_main", Vertex), ("fs_main", Fragment)] {
            assert!(resolve.entry_points.iter().any(|ep| ep.name == name && ep.stage == stage));
        }
    }
}
