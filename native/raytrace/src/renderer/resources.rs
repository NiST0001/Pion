//! Device limits, image accounting, pipeline bindings and frame allocations.
use super::*;
use bytemuck::Pod;

pub(super) const BACKGROUND_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub(super) const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub(super) const REFLECTED_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub(super) const GUIDE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
pub(super) fn validate_lens_limits(limits: &wgpu::Limits, owner: &str) -> Result<(), String> {
    // Optics and resolve each bind the existing three read-only storage buffers.
    if limits.max_storage_buffers_per_shader_stage < 3 {
        return Err(format!("{owner} requires three storage buffers per shader stage"));
    }
    if limits.max_sampled_textures_per_shader_stage < 5 {
        return Err(format!("{owner} requires five sampled textures for Screen composition"));
    }
    // Screen shares eight descriptor-mask atomics, independent of the image budget.
    if limits.max_compute_workgroup_storage_size < 32 {
        return Err(format!("{owner} requires 32 bytes of compute workgroup storage"));
    }
    // Optics and resolve use frame (including chat), lens input, material and style.
    let uniform_bytes = chat_glass::ChatGlass::UNIFORM_SIZE;
    if limits.max_uniform_buffers_per_shader_stage < 4
        || u64::from(limits.max_uniform_buffer_binding_size) < uniform_bytes
        || limits.max_buffer_size < uniform_bytes
    {
        return Err(format!("{owner} requires four uniform buffers per stage and a {uniform_bytes}-byte uniform binding"));
    }
    Ok(())
}

pub(super) fn startup_optical_size((width, height): (u32, u32), options: &RenderOptions, limits: &wgpu::Limits,
    forced_colors_only: bool) -> Result<Option<(u32, u32)>, String> {
    if forced_colors_only {
        validate_target_size(width, height, limits)?;
        return Ok(None);
    }
    validate_lens_limits(limits, "device")?;
    frame_size(width, height, options, limits).map(Some)
}
pub(super) fn validate_target_size(width: u32, height: u32, limits: &wgpu::Limits) -> Result<(), String> {
    let max = limits.max_texture_dimension_2d;
    if width == 0 || height == 0 || width > max || height > max { return Err("frame dimensions exceed GPU limits".into()); }
    Ok(())
}
pub(super) fn frame_size(width: u32, height: u32, options: &RenderOptions, limits: &wgpu::Limits) -> Result<(u32, u32), String> {
    validate_target_size(width, height, limits)?;
    let scaled = |n| ((f64::from(n) * f64::from(options.render_scale)).round() as u32).max(1);
    let size = (scaled(width), scaled(height));
    validate_target_size(size.0, size.1, limits)?;
    frame_image_bytes(size).ok_or("HDR frame image size overflow")?;
    Ok(size)
}
pub(super) fn frame_image_bytes(size: (u32, u32)) -> Option<u64> {
    let pixels = u64::from(size.0) * u64::from(size.1);
    let stride: u64 = [BACKGROUND_FORMAT, HDR_FORMAT, REFLECTED_FORMAT, GUIDE_FORMAT].iter()
        .map(|format| u64::from(format.block_copy_size(None).expect("frame formats are uncompressed"))).sum();
    // Media input, in-flight allocations and swapchain are additional.
    pixels.checked_mul(stride)?.checked_add(lens::FrostFrame::byte_size(size)?)
}
fn storage<T: Pod + Zeroable>(device: &wgpu::Device, label: &str, data: &[T]) -> Result<wgpu::Buffer, String> {
    let bytes = if data.is_empty() { bytemuck::bytes_of(&T::zeroed()).to_vec() } else { bytemuck::cast_slice(data).to_vec() };
    if bytes.len() as u64 > device.limits().max_storage_buffer_binding_size as u64 { return Err(format!("{label} exceeds storage binding limit")); }
    Ok(device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: &bytes, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST }))
}
impl Optics {
    pub(super) fn new(device: &wgpu::Device, scene: &Scene, format: wgpu::TextureFormat,
        options: RenderOptions, size: (u32, u32)) -> Result<Self, String> {
        let pipelines = Pipelines { lens: lens::LensPipelines::new(device, format, options),
            alternate_lens: None, frost: lens::FrostPipelines::new(device) };
        let uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("raytrace-uniform"), size: chat_glass::ChatGlass::UNIFORM_SIZE, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let lens_input_uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("lens surface and source"), size: lens::LENS_INPUT_SIZE, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false });
        let ui_material_buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("ui-material"), size: std::mem::size_of::<GpuUiMaterial>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let ui_lights_buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("ui-lights"), size: std::mem::size_of::<GpuUiLight>() as u64, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let ui_style_buffer = device.create_buffer(&wgpu::BufferDescriptor {label:Some("ui optical controls"),size:std::mem::size_of::<GpuUiStyle>() as u64,
            usage:wgpu::BufferUsages::UNIFORM|wgpu::BufferUsages::COPY_DST,mapped_at_creation:false});
        let buffers = SceneBuffers::new(device, scene)?;
        let frame = FrameResources::new(device, &pipelines, &uniform, &lens_input_uniform, &ui_material_buffer,
            &ui_lights_buffer, &ui_style_buffer, &buffers, size, None);
        Ok(Self { pipelines, uniform, lens_input_uniform, ui_style_buffer, ui_material_buffer, ui_lights_buffer,
            ui_lights_capacity: 1, buffers, frame })
    }

    pub(super) fn optical_group(&self, device: &wgpu::Device, lights: &wgpu::Buffer, media: Option<&wgpu::TextureView>) -> wgpu::BindGroup {
        self.frame.optical_group(device, &self.pipelines.lens, &self.uniform, &self.lens_input_uniform,
            &self.ui_material_buffer, lights, &self.ui_style_buffer, &self.buffers, media)
    }

    pub(super) fn background_bindings(&self, device: &wgpu::Device, media: Option<&wgpu::TextureView>) -> (wgpu::BindGroup, wgpu::BindGroup) {
        let source = self.frame.frost.source_group(device, &self.pipelines.frost,
            &self.uniform, &self.lens_input_uniform, media.unwrap_or(&self.frame.background_view));
        (source, self.optical_group(device, &self.ui_lights_buffer, media))
    }
}

impl SceneBuffers {
    pub(super) fn new(device: &wgpu::Device, scene: &Scene) -> Result<Self, String> {
        let mut primitives = scene.primitives.clone();
        // The attachment, sidebar and topbar may register after initial allocation.
        primitives.resize(primitives.len() + 3, GpuPrimitive::zeroed());
        Ok(Self {
            primitives: storage(device, "primitives", &primitives)?,
            accepted_lens_slots: Some(LensPrimitiveSlots::from_primitives(&scene.primitives)),
            materials: storage(device, "materials", &scene.materials)?,
        })
    }
}
pub(super) fn layout(device: &wgpu::Device, entries: Vec<wgpu::BindGroupLayoutEntry>) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("raytrace-bindings"), entries: &entries })
}
pub(super) fn entry(binding: u32, visibility: wgpu::ShaderStages, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility, ty, count: None }
}
pub(super) fn uniform_entry(visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    entry(0, visibility, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: std::num::NonZeroU64::new(std::mem::size_of::<GpuUniforms>() as u64) })
}
pub(super) fn texture_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    entry(binding, visibility, wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false })
}
pub(super) fn image_entry(binding: u32, format: wgpu::TextureFormat) -> wgpu::BindGroupLayoutEntry {
    entry(binding, wgpu::ShaderStages::COMPUTE, wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format, view_dimension: wgpu::TextureViewDimension::D2 })
}
pub(super) fn compute_pipeline(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, module: &wgpu::ShaderModule, name: &str) -> wgpu::ComputePipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(name), bind_group_layouts: &[Some(layout)], immediate_size: 0 });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some(name), layout: Some(&pipeline_layout), module, entry_point: Some(name), compilation_options: Default::default(), cache: None })
}
pub(super) fn bind(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, resources: Vec<wgpu::BindingResource<'_>>) -> wgpu::BindGroup {
    let entries: Vec<_> = resources.into_iter().enumerate().map(|(binding, resource)| wgpu::BindGroupEntry { binding: binding as u32, resource }).collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("raytrace-resources"), layout, entries: &entries })
}

pub(super) fn frame_texture(device: &wgpu::Device, label: &str, size: (u32, u32), format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label), size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage, view_formats: &[],
    })
}

impl FrameResources {
    pub(super) fn new(device: &wgpu::Device, pipelines: &Pipelines, uniform: &wgpu::Buffer, lens_input: &wgpu::Buffer,
        material: &wgpu::Buffer, lights: &wgpu::Buffer, style: &wgpu::Buffer, buffers: &SceneBuffers,
        size: (u32, u32), media: Option<&wgpu::TextureView>) -> Self {
        use wgpu::TextureUsages as Usage;
        let background_texture = frame_texture(device, "native backdrop", size, BACKGROUND_FORMAT,
            Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING | Usage::COPY_SRC | Usage::COPY_DST);
        let background_view = background_texture.create_view(&Default::default());
        let source = media.unwrap_or(&background_view);
        let frost = lens::FrostFrame::new(device, &pipelines.frost, size, uniform, lens_input, source);
        let mut outputs = Usage::STORAGE_BINDING | Usage::TEXTURE_BINDING;
        // GPU regression fixtures can seed a sentinel texel to verify that a
        // workgroup really skipped stores, in addition to comparing full output.
        if cfg!(test) { outputs |= Usage::COPY_SRC | Usage::COPY_DST; }
        let hdr = frame_texture(device, "lens HDR", size, HDR_FORMAT,
            outputs | Usage::RENDER_ATTACHMENT | Usage::COPY_DST | Usage::COPY_SRC);
        let reflected = frame_texture(device, "lens reflected", size, REFLECTED_FORMAT, outputs);
        let guide = frame_texture(device, "lens guide", size, GUIDE_FORMAT,
            outputs | Usage::COPY_SRC | Usage::COPY_DST | Usage::RENDER_ATTACHMENT);
        let hv = hdr.create_view(&Default::default());
        let rv = reflected.create_view(&Default::default());
        let gv = guide.create_view(&Default::default());
        let lens_optics = pipelines.lens.optical_group(device, uniform, buffers, source, &hv, &rv, &gv,
            lens_input, material, lights, style, &frost);
        let lens_resolve = pipelines.lens.resolve_group(device, uniform, &hv, &gv, &rv,
            lens_input, buffers, material, lights, style);
        Self { lens_optics, lens_resolve, frost, background_view,
            background_valid: false, replay_active: false, transcript: None, layered: None, hdr, hdr_view: hv,
            #[cfg(test)] reflected,
            reflected_view: rv,
            guide,
            guide_view: gv, size, frost_valid: false,
            lens_valid: false }
    }

    pub(super) fn optical_group(&self, device: &wgpu::Device, lens: &lens::LensPipelines, uniform: &wgpu::Buffer,
        lens_input: &wgpu::Buffer, material: &wgpu::Buffer, lights: &wgpu::Buffer, style: &wgpu::Buffer,
        buffers: &SceneBuffers, media: Option<&wgpu::TextureView>) -> wgpu::BindGroup {
        lens.optical_group(device, uniform, buffers, media.unwrap_or(&self.background_view),
            &self.hdr_view, &self.reflected_view, &self.guide_view, lens_input, material, lights, style, &self.frost)
    }

    pub(super) fn resolve_group(&self, device: &wgpu::Device, lens: &lens::LensPipelines, uniform: &wgpu::Buffer,
        lens_input: &wgpu::Buffer, buffers: &SceneBuffers,
        material: &wgpu::Buffer, lights: &wgpu::Buffer, style: &wgpu::Buffer) -> wgpu::BindGroup {
        lens.resolve_group(device, uniform, &self.hdr_view,
            &self.guide_view, &self.reflected_view, lens_input, buffers, material, lights, style)
    }
}

pub(super) fn compute(encoder: &mut wgpu::CommandEncoder, pipeline: &wgpu::ComputePipeline, group: &wgpu::BindGroup, size: (u32, u32), timestamp_writes: Option<wgpu::ComputePassTimestampWrites<'_>>) {
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("raytrace-compute"), timestamp_writes });
    pass.set_pipeline(pipeline); pass.set_bind_group(0, group, &[]);
    pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
}
