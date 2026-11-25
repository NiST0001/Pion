//! Bounded, background-only HDR bloom. Two quarter-resolution images, no temporal state.
use wgpu::util::DeviceExt;

pub(crate) fn extent(size: (u32, u32)) -> (u32, u32) {
    (size.0.div_ceil(4).max(1), size.1.div_ceil(4).max(1))
}
pub(crate) fn byte_size(size: (u32, u32)) -> Option<u64> {
    let (width, height) = extent(size);
    u64::from(width).checked_mul(u64::from(height))?.checked_mul(2 * 8)
}

pub(crate) struct Targets {
    _textures: [wgpu::Texture; 2],
    views: [wgpu::TextureView; 2],
    source: wgpu::BindGroup,
    ping: wgpu::BindGroup,
    pong: wgpu::BindGroup,
}
pub(crate) struct DotBloom {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    downsample: wgpu::RenderPipeline,
    horizontal: wgpu::RenderPipeline,
    vertical: wgpu::RenderPipeline,
    compose: wgpu::RenderPipeline,
    targets: Targets,
}
impl DotBloom {
    pub(crate) fn new(device: &wgpu::Device, source: &wgpu::TextureView, size: (u32, u32)) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("dot-bloom-layout"), entries: &[
                wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None },
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
                wgpu::BindGroupLayoutEntry { binding: 2, visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false,
                        min_binding_size: std::num::NonZeroU64::new(16) }, count: None },
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("dot-bloom-linear"), mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear, ..Default::default()
        });
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("dot-bloom-uniform"), contents: &[0; 16],
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("dot-bloom"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/dot_bloom.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("dot-bloom"), bind_group_layouts: &[Some(&layout)], immediate_size: 0,
        });
        let pipeline = |entry: &str, additive: bool| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(entry), layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(entry), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba16Float,
                    blend: additive.then_some(wgpu::BlendState {
                        color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add },
                        alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add },
                    }), write_mask: wgpu::ColorWrites::ALL })] }),
            primitive: Default::default(), depth_stencil: None, multisample: Default::default(), multiview_mask: None, cache: None,
        });
        let downsample = pipeline("downsample", false);
        let horizontal = pipeline("horizontal", false);
        let vertical = pipeline("vertical", false);
        let compose = pipeline("compose", true);
        let targets = Targets::new(device, &layout, &sampler, &uniform, source, size);
        Self { layout, sampler, uniform, downsample, horizontal, vertical, compose, targets }
    }
    // Resize only images and their bindings; keep the compiled pipelines and uniform.
    pub(crate) fn resized(&self, device: &wgpu::Device, source: &wgpu::TextureView, size: (u32, u32)) -> Targets {
        Targets::new(device, &self.layout, &self.sampler, &self.uniform, source, size)
    }
    pub(crate) fn replace_targets(&mut self, targets: Targets) { self.targets = targets; }
    pub(crate) fn encode(&self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView, size: (u32, u32), gain: f32) {
        if gain == 0.0 { return; }
        queue.write_buffer(&self.uniform, 0, bytemuck::cast_slice(&[gain, size.0 as f32, size.1 as f32, 0.0]));
        let draw = |encoder: &mut wgpu::CommandEncoder, pipeline: &wgpu::RenderPipeline,
            group: &wgpu::BindGroup, view: &wgpu::TextureView, load| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("dot-background-bloom"), color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view, depth_slice: None, resolve_target: None,
                    ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
                })], ..Default::default()
            });
            pass.set_pipeline(pipeline); pass.set_bind_group(0, group, &[]); pass.draw(0..3, 0..1);
        };
        let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        draw(encoder, &self.downsample, &self.targets.source, &self.targets.views[0], clear);
        draw(encoder, &self.horizontal, &self.targets.ping, &self.targets.views[1], clear);
        draw(encoder, &self.vertical, &self.targets.pong, &self.targets.views[0], clear);
        // This pass binds only blurred ping as a source. Original background is exclusively an attachment.
        draw(encoder, &self.compose, &self.targets.ping, target, wgpu::LoadOp::Load);
    }
}
impl Targets {
    fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, sampler: &wgpu::Sampler,
        uniform: &wgpu::Buffer, source: &wgpu::TextureView, size: (u32, u32)) -> Self {
        let (width, height) = extent(size);
        let textures = std::array::from_fn(|_| device.create_texture(&wgpu::TextureDescriptor {
            label: Some("dot-bloom-quarter"), size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[],
        }));
        let views = textures.each_ref().map(|texture| texture.create_view(&Default::default()));
        let group = |view| device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("dot-bloom-source"), layout, entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: uniform.as_entire_binding() },
            ],
        });
        let source = group(source);
        let ping = group(&views[0]);
        let pong = group(&views[1]);
        Self { _textures: textures, views, source, ping, pong }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quarter_pair_resource_math() {
        assert_eq!(extent((1, 1)), (1, 1));
        assert_eq!(extent((9, 5)), (3, 2));
        assert_eq!(byte_size((9, 5)), Some(96));
        assert_eq!(byte_size((3840, 2160)), Some(960 * 540 * 16));
        assert_eq!(byte_size((u32::MAX, u32::MAX)), None);
    }
    #[test]
    fn shader_types_and_bounded_filter() {
        let source = include_str!("shaders/dot_bloom.wgsl");
        let module = naga::front::wgsl::parse_str(source).expect("dot bloom WGSL");
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module).expect("dot bloom types");
        for entry in ["vs", "downsample", "horizontal", "vertical", "compose"] {
            assert!(module.entry_points.iter().any(|point| point.name == entry));
        }
        assert!(source.contains("offset = -2; offset <= 2"));
        assert!(source.contains("d * d / 0.4225"));
        assert!(source.contains("luminance - 0.7"));
        assert!(!source.contains("texture_storage"));
    }
}
