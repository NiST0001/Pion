//! Deterministic screen-space lens and its display resolve.
use super::*;
use crate::gpu_types::GpuMaterial;
use std::num::NonZeroU64;

const LIGHT_SUPPORT: &str = include_str!("shaders/light_support.wgsl");
const UI_MATERIAL: &str = include_str!("shaders/ui_material.wgsl");
const LENS_AREA: &str = include_str!("shaders/lens_area.wgsl");
const LENS_ENTRY: &str = "lens_main";
pub(super) const LENS_INPUT_SIZE: u64 = 16;
const STYLE_SIZE: u64 = std::mem::size_of::<GpuUiStyle>() as u64;
const UI_MATERIAL_SIZE: u64 = std::mem::size_of::<GpuUiMaterial>() as u64;
const UI_LIGHT_STRIDE: u64 = std::mem::size_of::<GpuUiLight>() as u64;
const FROST_SOURCE: &str = include_str!("shaders/lens_frost.wgsl");
const FROST_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
// Half-resolution start, then enough levels to bracket sigma=32 framebuffer px.
const FROST_MAX_LEVELS: u32 = 6;

pub(super) fn source() -> String {
    [
        LIGHT_SUPPORT,
        UI_MATERIAL,
        include_str!("shaders/media_sample.wgsl"),
        LENS_AREA,
        include_str!("shaders/lens_lights.wgsl"),
        include_str!("shaders/lens_bevel_lamp.wgsl"),
        include_str!("shaders/chat_glass.wgsl"),
        include_str!("shaders/lens_optics.wgsl"),
    ]
    .join("\n")
}

pub(super) fn resolve_source() -> String {
    [
        LIGHT_SUPPORT,
        UI_MATERIAL,
        LENS_AREA,
        include_str!("shaders/lens_core.wgsl"),
        include_str!("shaders/resolve.wgsl"),
    ]
    .join("\n")
}

pub(super) struct LensPipelines {
    pub(super) compute: wgpu::ComputePipeline,
    pub(super) resolve: wgpu::RenderPipeline,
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
        view_dimension: wgpu::TextureViewDimension::D2,
        multisampled: false,
    })
}

fn frost_sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    entry(binding, wgpu::ShaderStages::COMPUTE,
        wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering))
}

pub(super) struct FrostPipelines {
    seed: wgpu::ComputePipeline,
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
            texture_entry(2, c), image_entry(3, FROST_FORMAT)]);
        let reduce_layout = layout(device, vec![image_entry(3, FROST_FORMAT),
            frost_texture_entry(5), frost_sampler_entry(7)]);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lens frost sources"),
            source: wgpu::ShaderSource::Wgsl(FROST_SOURCE.into()),
        });
        let seed = compute_pipeline(device, &seed_layout, &module, "frost_seed");
        let reduce = compute_pipeline(device, &reduce_layout, &module, "frost_reduce");
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("lens frost linear clamp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self { seed, reduce, seed_layout, reduce_layout, sampler }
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
        use wgpu::BindingResource::{Sampler, TextureView};
        assert!(size.0 > 0 && size.1 > 0);
        let sizes: Vec<_> = frost_sizes(size).collect();
        let base_size = sizes[0];
        let backdrop = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lens frost linear backdrop"),
            size: wgpu::Extent3d { width: base_size.0, height: base_size.1, depth_or_array_layers: 1 },
            mip_level_count: sizes.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FROST_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
        });
        let level_view = |level| backdrop.create_view(&wgpu::TextureViewDescriptor {
            base_mip_level: level, mip_level_count: Some(1), ..Default::default()
        });
        let seed_output = level_view(0);
        let source = Self::bind_source(device, p, uniform, lens_input_uniform, background_view, &seed_output);
        let reductions = sizes.iter().copied().enumerate().skip(1).map(|(level, size)| {
            let level = level as u32;
            let output = level_view(level);
            let input = level_view(level - 1);
            let entries = [
                (3, TextureView(&output)),
                (5, TextureView(&input)),
                (7, Sampler(&p.sampler)),
            ].map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource });
            (size, device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lens frost reduction"), layout: &p.reduce_layout, entries: &entries,
            }))
        }).collect();
        Self { source, backdrop: backdrop.create_view(&Default::default()),
            sampler: p.sampler.clone(), seed_output, base_size, reductions }
    }

    fn bind_source(device: &wgpu::Device, p: &FrostPipelines, uniform: &wgpu::Buffer,
        lens_input_uniform: &wgpu::Buffer, background_view: &wgpu::TextureView,
        output: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        use wgpu::BindingResource::{Buffer, TextureView};
        bind(device, &p.seed_layout, vec![uniform.as_entire_binding(),
            Buffer(wgpu::BufferBinding { buffer: lens_input_uniform, offset: 0, size: NonZeroU64::new(LENS_INPUT_SIZE) }),
            TextureView(background_view), TextureView(output)])
    }

    pub(super) fn source_group(&self, device: &wgpu::Device, p: &FrostPipelines,
        uniform: &wgpu::Buffer, lens_input_uniform: &wgpu::Buffer, background_view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        Self::bind_source(device, p, uniform, lens_input_uniform, background_view, &self.seed_output)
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
        seed.set_pipeline(&p.seed);
        seed.set_bind_group(0, &self.source, &[]);
        seed.dispatch_workgroups(self.base_size.0.div_ceil(8), self.base_size.1.div_ceil(4), 1);
        drop(seed);
        for (i, &(size, ref group)) in self.reductions.iter().enumerate() {
            let end_writes = if i + 1 == self.reductions.len() {
                writes.as_ref().map(|writes| wgpu::ComputePassTimestampWrites {
                    query_set: writes.query_set,
                    beginning_of_pass_write_index: None,
                    end_of_pass_write_index: writes.end_of_pass_write_index,
                })
            } else { None };
            compute(encoder, &p.reduce, group, size, end_writes);
        }
    }
}

impl LensPipelines {
    pub(super) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let c = wgpu::ShaderStages::COMPUTE;
        let f = wgpu::ShaderStages::FRAGMENT;
        let read = wgpu::BufferBindingType::Storage { read_only: true };
        let uniform = wgpu::BufferBindingType::Uniform;
        let optical_layout = layout(
            device,
            vec![
                buffer_entry(0, c, wgpu::BufferBindingType::Uniform, chat_glass::ChatGlass::UNIFORM_SIZE),
                buffer_entry(1, c, read, std::mem::size_of::<GpuPrimitive>() as u64),
                buffer_entry(2, c, read, std::mem::size_of::<GpuMaterial>() as u64),
                texture_entry(3, c),
                image_entry(4, wgpu::TextureFormat::Rgba16Float),
                image_entry(5, wgpu::TextureFormat::Rgba16Float),
                image_entry(6, wgpu::TextureFormat::Rgba32Float),
                frost_texture_entry(7),
                frost_sampler_entry(9),
                buffer_entry(14, c, uniform, LENS_INPUT_SIZE),
                buffer_entry(15, c, uniform, UI_MATERIAL_SIZE),
                buffer_entry(17, c, read, UI_LIGHT_STRIDE),
                buffer_entry(18, c, uniform, STYLE_SIZE),
            ],
        );
        let lens_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lens preview optics"),
            source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        let compute = compute_pipeline(device, &optical_layout, &lens_module, LENS_ENTRY);

        let resolve_layout = layout(
            device,
            vec![
                uniform_entry(f),
                texture_entry(1, f),
                texture_entry(2, f),
                texture_entry(3, f),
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
                compilation_options: Default::default(),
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
        Self {
            compute,
            resolve,
            optical_layout,
            resolve_layout,
        }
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
            (9, Sampler(&frost.sampler)),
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
        ]
        .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource });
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
    fn lens_shaders_validate_with_only_preview_dependencies() {
        fn validate(source: &str, expected_bindings: &[u32], storage_buffers: &[u32]) -> naga::Module {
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
                    "frost_seed" => &[0, 1, 2, 3],
                    "frost_reduce" => &[3, 5, 7],
                    LENS_ENTRY => &[0, 1, 2, 3, 4, 5, 6, 7, 9, 14, 15, 17, 18],
                    "fs_main" => &[0, 1, 2, 3, 15, 17, 18],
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
            module
        }

        use naga::ShaderStage::{Compute, Fragment, Vertex};
        let optics = validate(&source(), &[0, 1, 2, 3, 4, 5, 6, 7, 9, 14, 15, 17, 18], &[1, 2, 17]);
        let frost = validate(FROST_SOURCE, &[0, 1, 2, 3, 5, 7], &[]);
        assert_eq!(frost.entry_points.len(), 2);
        for (name, workgroup_size) in [("frost_seed", [8, 4, 1]), ("frost_reduce", [8, 8, 1])] {
            assert!(frost.entry_points.iter().any(|ep|
                ep.name == name && ep.stage == Compute && ep.workgroup_size == workgroup_size));
        }
        assert_eq!(optics.entry_points.len(), 1);
        assert_eq!(optics.entry_points[0].name, LENS_ENTRY);
        assert_eq!(optics.entry_points[0].stage, Compute);
        let resolve = validate(&resolve_source(), &[0, 1, 2, 3, 15, 17, 18], &[17]);
        assert_eq!(resolve.entry_points.len(), 2);
        for (name, stage) in [("vs_main", Vertex), ("fs_main", Fragment)] {
            assert!(resolve.entry_points.iter().any(|ep| ep.name == name && ep.stage == stage));
        }
    }
}
