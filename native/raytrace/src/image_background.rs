//! Local sRGB media texture shared by the linear HDR background and glass paths.

const MAX_IMAGE_BYTES: u64 = 64 * 1024 * 1024;

fn image_bytes(width: u32, height: u32, max_dimension: u32) -> Result<u64, String> {
    if width == 0 || height == 0 || width > max_dimension || height > max_dimension {
        return Err("image background dimensions exceed device limits".into());
    }
    let bytes = u64::from(width).checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| "image background size overflow".to_string())?;
    if bytes > MAX_IMAGE_BYTES || width.checked_mul(4).is_none() {
        return Err("image background exceeds byte budget".into());
    }
    Ok(bytes)
}

pub(crate) struct ImageBackground {
    texture: wgpu::Texture,
    width: u32,
    height: u32,
    group: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
}

impl ImageBackground {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, uniform: &wgpu::Buffer, width: u32, height: u32, rgba: &[u8]) -> Result<Self, String> {
        let bytes = image_bytes(width, height, device.limits().max_texture_dimension_2d)?;
        if u64::try_from(rgba.len()).ok() != Some(bytes) {
            return Err("image background RGBA byte count mismatch".into());
        }
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("image-background"), size, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            rgba, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) }, size,
        );
        let view = texture.create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("image-background"), address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge, mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear, ..Default::default()
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("image-background"), entries: &[
                wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: std::num::NonZeroU64::new(176) }, count: None },
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None },
                wgpu::BindGroupLayoutEntry { binding: 2, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
            ],
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("image-background"), layout: &layout, entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&sampler) },
        ] });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("image-background"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/image_background.wgsl").into()) });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("image-background"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("image-background"), layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("fs_main"), compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba16Float, blend: None, write_mask: wgpu::ColorWrites::ALL })] }),
            primitive: Default::default(), depth_stencil: None, multisample: Default::default(), multiview_mask: None, cache: None,
        });
        Ok(Self { texture, width, height, group, pipeline })
    }

    pub(crate) fn update(&self, queue: &wgpu::Queue, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
        if (width, height) != (self.width, self.height) { return Err("media frame dimensions changed".into()); }
        let bytes = image_bytes(width, height, width.max(height))?;
        if u64::try_from(rgba.len()).ok() != Some(bytes) { return Err("image background RGBA byte count mismatch".into()); }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &self.texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            rgba, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        Ok(())
    }

    pub(crate) fn encode(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, timestamp: Option<wgpu::RenderPassTimestampWrites<'_>>) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("image-background"), color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target, depth_slice: None, resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })], timestamp_writes: timestamp, ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba_size_and_budget() {
        assert_eq!(image_bytes(2880, 2880, 8192).unwrap(), 33_177_600);
        assert!(image_bytes(0, 1, 8192).is_err());
        assert!(image_bytes(8192, 8192, 8192).is_err());
        assert!(image_bytes(8193, 1, 8192).is_err());
        assert!(image_bytes(u32::MAX, u32::MAX, u32::MAX).is_err());
    }

    #[test]
    fn centered_cover_scales_short_axis() {
        fn uv_scale(view: (f32, f32), image: (f32, f32)) -> (f32, f32) {
            let scale = (view.0 / image.0).max(view.1 / image.1);
            (view.0 / (image.0 * scale), view.1 / (image.1 * scale))
        }
        assert_eq!(uv_scale((1600.0, 900.0), (1000.0, 1000.0)), (1.0, 0.5625));
        assert_eq!(uv_scale((900.0, 1600.0), (1000.0, 1000.0)), (0.5625, 1.0));
    }
}
