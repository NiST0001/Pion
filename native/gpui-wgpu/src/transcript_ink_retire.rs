//! Local HDR delta retirement for a source initialized from already composited optics.
//! Marker-delimited segments reuse two snapshots; nested scopes never double-retire ink.
use wgpu::util::DeviceExt;

pub(crate) struct InkRetire {
    pipeline: wgpu::ComputePipeline,
    snapshots: Option<[wgpu::Texture; 2]>,
}

impl InkRetire {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("transcript-ink-retire"),
            source: wgpu::ShaderSource::Wgsl(include_str!("transcript_ink_retire.wgsl").into()),
        });
        let mut entries = vec![wgpu::BindGroupLayoutEntry {
            binding: 0, visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false,
                min_binding_size: std::num::NonZeroU64::new(32) }, count: None,
        }];
        entries.extend((1..=3).map(|binding| wgpu::BindGroupLayoutEntry {
            binding, visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None,
        }));
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 4, visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly,
                format: wgpu::TextureFormat::Rgba16Float, view_dimension: wgpu::TextureViewDimension::D2 }, count: None,
        });
        let group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &entries });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None, bind_group_layouts: &[Some(&group)], immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("transcript-ink-retire"), layout: Some(&layout), module: &module,
            entry_point: Some("retire"), compilation_options: Default::default(), cache: None,
        });
        Self { pipeline, snapshots: None }
    }

    pub(crate) fn release_images(&mut self) { self.snapshots = None; }

    pub(crate) fn prepare(&mut self, device: &wgpu::Device, rect: [u32; 4]) {
        let [_, _, width, height] = rect;
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        if self.snapshots.as_ref().is_some_and(|s| s[0].size() == size) { return; }
        self.snapshots = Some(std::array::from_fn(|_| device.create_texture(&wgpu::TextureDescriptor {
            label: Some("transcript-ink-retire-local"), size, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[],
        })));
    }

    pub(crate) fn snapshot(&self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView,
        [x, y, width, height]: [u32; 4], after: bool,
    ) {
        encoder.copy_texture_to_texture(wgpu::TexelCopyTextureInfo {
            origin: wgpu::Origin3d { x, y, z: 0 }, ..view.texture().as_image_copy()
        }, self.snapshots.as_ref().unwrap()[usize::from(after)].as_image_copy(),
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 });
    }

    pub(crate) fn retire(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView, guide: &wgpu::TextureView, rect: [u32; 4], retired: u32,
    ) {
        let [x, y, width, height] = rect;
        // Immutable per-event buffer: queue writes to one shared buffer would
        // alias earlier dispatch parameters inside the caller's encoder.
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("transcript-ink-retire-params"), usage: wgpu::BufferUsages::UNIFORM,
            contents: bytemuck::cast_slice(&[x, y, width, height, retired, 0, 0, 0]),
        });
        let snapshots = self.snapshots.as_ref().unwrap();
        let before = snapshots[0].create_view(&Default::default());
        let after = snapshots[1].create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None, layout: &self.pipeline.get_bind_group_layout(0), entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&before) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&after) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(guide) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(target) },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("transcript-ink-retire"), timestamp_writes: None });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
    }
}
