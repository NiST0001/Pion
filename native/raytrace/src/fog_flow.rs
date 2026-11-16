//! GPU density transport; lighting remains owned by the CPU fog field.
use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FlowUniform {
    domain_min: [f32; 4],
    domain_size: [f32; 4],
    timing: [f32; 4],
    dimensions: [u32; 4],
}

pub(crate) struct FogFlow {
    // Keep the textures alive alongside their views and bind groups.
    _density: [wgpu::Texture; 2],
    _output: wgpu::Texture,
    output_view: wgpu::TextureView,
    uniform: wgpu::Buffer,
    advect: wgpu::ComputePipeline,
    compose: wgpu::ComputePipeline,
    advect_groups: [wgpu::BindGroup; 2],
    compose_groups: [wgpu::BindGroup; 2],
    dimensions: [u32; 3],
    min: [f32; 3],
    size: [f32; 3],
    current: usize,
}

impl FogFlow {
    pub(crate) fn new(device: &wgpu::Device, source: &wgpu::TextureView, sampler: &wgpu::Sampler, dimensions: [u32; 3], min: [f32; 3], size: [f32; 3]) -> Self {
        let texture = |label, copy_src| device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: dimensions[0], height: dimensions[1], depth_or_array_layers: dimensions[2] },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING | if copy_src { wgpu::TextureUsages::COPY_SRC } else { wgpu::TextureUsages::empty() },
            view_formats: &[],
        });
        let density = [texture("fog-flow-density-0", false), texture("fog-flow-density-1", false)];
        let density_views = density.each_ref().map(|t| t.create_view(&Default::default()));
        let output = texture("fog-flow-output", true);
        let output_view = output.create_view(&Default::default());
        let uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("fog-flow-uniform"), size: 64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty, count: None };
        let sampled = || wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D3, multisampled: false };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fog-flow-layout"), entries: &[
                entry(0, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: std::num::NonZeroU64::new(64) }),
                entry(1, sampled()), entry(2, sampled()),
                entry(3, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
                entry(4, wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format: wgpu::TextureFormat::Rgba16Float, view_dimension: wgpu::TextureViewDimension::D3 }),
            ],
        });
        let group = |input: &wgpu::TextureView, target: &wgpu::TextureView| device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fog-flow-group"), layout: &layout, entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(source) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(input) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(sampler) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(target) },
            ],
        });
        let advect_groups = [group(&density_views[0], &density_views[1]), group(&density_views[1], &density_views[0])];
        let compose_groups = [group(&density_views[0], &output_view), group(&density_views[1], &output_view)];
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("fog-flow"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/fog_flow.wgsl").into()) });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("fog-flow"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let pipeline = |name| device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some(name), layout: Some(&pipeline_layout), module: &module, entry_point: Some(name), compilation_options: Default::default(), cache: None });
        let advect = pipeline("advect");
        let compose = pipeline("compose");
        Self { _density: density, _output: output, output_view, uniform, advect, compose, advect_groups, compose_groups, dimensions, min, size, current: 0 }
    }

    pub(crate) fn view(&self) -> &wgpu::TextureView { &self.output_view }
    #[cfg(test)]
    pub(crate) fn output_texture(&self) -> &wgpu::Texture { &self._output }

    pub(crate) fn prepare(&self, queue: &wgpu::Queue, dt: f32, phase: f32, reset: bool) {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        let phase = if phase.is_finite() { phase.rem_euclid(240.0) } else { 0.0 };
        let uniform = FlowUniform {
            domain_min: [self.min[0], self.min[1], self.min[2], 0.0],
            domain_size: [self.size[0], self.size[1], self.size[2], 0.0],
            timing: [dt, phase, if reset { 1.0 } else { 0.0 }, 0.0],
            dimensions: [self.dimensions[0], self.dimensions[1], self.dimensions[2], 0],
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
    }

    pub(crate) fn encode_advect(&self, encoder: &mut wgpu::CommandEncoder, writes: Option<wgpu::ComputePassTimestampWrites<'_>>) {
        self.encode(encoder, &self.advect, &self.advect_groups[self.current], writes);
    }
    pub(crate) fn encode_compose(&self, encoder: &mut wgpu::CommandEncoder, advanced: bool, writes: Option<wgpu::ComputePassTimestampWrites<'_>>) {
        self.encode(encoder, &self.compose, &self.compose_groups[self.current ^ usize::from(advanced)], writes);
    }
    fn encode(&self, encoder: &mut wgpu::CommandEncoder, pipeline: &wgpu::ComputePipeline, group: &wgpu::BindGroup, timestamp_writes: Option<wgpu::ComputePassTimestampWrites<'_>>) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("fog-flow"), timestamp_writes });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.dispatch_workgroups(self.dimensions[0].div_ceil(8), self.dimensions[1].div_ceil(8), self.dimensions[2].div_ceil(4));
    }
    pub(crate) fn commit(&mut self) { self.current ^= 1; }
}

#[cfg(test)]
mod tests {
    use super::FlowUniform;
    #[test]
    fn uniform_is_four_vec4s() { assert_eq!(std::mem::size_of::<FlowUniform>(), 64); }
}
