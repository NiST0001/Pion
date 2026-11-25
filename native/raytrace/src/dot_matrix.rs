//! Host-prefitted text/SVG alpha masks; no font, file or media ownership.
use wgpu::util::DeviceExt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum DotAnimation {
    #[default]
    Cycle = 0,
    Wave = 1,
    Scan = 2,
    Ripple = 3,
    Orbit = 4,
    Static = 5,
}
impl std::str::FromStr for DotAnimation {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "cycle" => Ok(Self::Cycle), "wave" => Ok(Self::Wave), "scan" => Ok(Self::Scan),
            "ripple" => Ok(Self::Ripple), "orbit" => Ok(Self::Orbit), "static" => Ok(Self::Static),
            _ => Err(format!("unknown dot matrix animation: {value}")),
        }
    }
}

fn validate_mask(width: u32, height: u32, alpha: &[u8], limit: u32) -> Result<(), String> {
    let bytes = u64::from(width) * u64::from(height);
    if width == 0 || height == 0 || width > limit || height > limit || bytes > 4 * 1024 * 1024
        || bytes != alpha.len() as u64 {
        return Err("dot matrix alpha mask dimensions or byte budget invalid".into());
    }
    Ok(())
}

/// Dot energy and palette settings. Direction is clockwise in screen degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DotStyle {
    pub brightness: f32,
    pub bloom: f32,
    pub gradient_direction: f32,
    pub gradient_animated: bool,
}
impl Default for DotStyle {
    fn default() -> Self {
        Self { brightness: 2.2, bloom: 1.0, gradient_direction: 0.0, gradient_animated: true }
    }
}
impl DotStyle {
    pub fn validate(self) -> Result<(), String> {
        for (name, value, max) in [("brightness", self.brightness, 4.0),
            ("bloom", self.bloom, 3.0), ("gradient direction", self.gradient_direction, 360.0)] {
            if !value.is_finite() || !(0.0..=max).contains(&value) {
                return Err(format!("dot matrix {name} must be finite and within 0..={max}"));
            }
        }
        Ok(())
    }
}

fn frame_key(animation: DotAnimation, style: DotStyle, size: (u32, u32), seconds: f64) -> [u32; 8] {
    let time = if animation == DotAnimation::Static { 0.0 } else { seconds.rem_euclid(256.0) as f32 };
    [size.0, size.1, time.to_bits(), animation as u32, style.brightness.to_bits(),
        style.bloom.to_bits(), style.gradient_direction.to_bits(),
        (if style.gradient_animated { 1.0_f32 } else { 0.0_f32 }).to_bits()]
}

pub(crate) struct DotMatrix {
    _mask: wgpu::Texture,
    pub(crate) uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
    animation: DotAnimation,
    style: DotStyle,
    accepted: Option<[u32; 8]>,
}
impl DotMatrix {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, width: u32, height: u32,
        alpha: &[u8], animation: DotAnimation) -> Result<Self, String> {
        validate_mask(width, height, alpha, device.limits().max_texture_dimension_2d)?;
        let mask = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("dot-matrix-alpha"), size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[],
        });
        queue.write_texture(mask.as_image_copy(), alpha, wgpu::TexelCopyBufferLayout {
            offset: 0, bytes_per_row: Some(width), rows_per_image: Some(height),
        }, wgpu::Extent3d { width, height, depth_or_array_layers: 1 });
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("dot-matrix-uniform"), contents: &[0; 32],
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("dot-matrix-layout"), entries: &[
                wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None },
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None },
            ],
        });
        let view = mask.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("dot-matrix-group"), layout: &layout, entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) },
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("dot-matrix"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/dot_matrix.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("dot-matrix"), bind_group_layouts: &[Some(&layout)], immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("dot-matrix"), layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs"), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba16Float, blend: None, write_mask: wgpu::ColorWrites::ALL })] }),
            primitive: Default::default(), depth_stencil: None, multisample: Default::default(), multiview_mask: None, cache: None,
        });
        Ok(Self { _mask: mask, uniform, group, pipeline, animation, style: DotStyle::default(), accepted: None })
    }
    pub(crate) fn animated(&self) -> bool { self.animation != DotAnimation::Static }
    pub(crate) fn set_animation(&mut self, animation: DotAnimation) {
        if self.animation != animation { self.animation = animation; self.accepted = None; }
    }
    pub(crate) fn style(&self) -> DotStyle { self.style }
    pub(crate) fn set_style(&mut self, style: DotStyle) -> Result<(), String> {
        style.validate()?;
        if self.style != style { self.style = style; self.accepted = None; }
        Ok(())
    }
    fn payload(&self, size: (u32, u32), seconds: f64) -> [u32; 8] {
        frame_key(self.animation, self.style, size, seconds)
    }
    pub(crate) fn dirty(&self, size: (u32, u32), seconds: f64) -> bool {
        self.accepted != Some(self.payload(size, seconds))
    }
    pub(crate) fn encode(&self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView, size: (u32, u32), seconds: f64) {
        let mut uniform = self.payload(size, seconds);
        uniform[6] = self.style.gradient_direction.to_radians().to_bits();
        queue.write_buffer(&self.uniform, 0, bytemuck::cast_slice(&uniform));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("dot-matrix-background"), color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target, depth_slice: None, resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })], ..Default::default()
        });
        pass.set_pipeline(&self.pipeline); pass.set_bind_group(0, &self.group, &[]); pass.draw(0..3, 0..1);
    }
    pub(crate) fn accept(&mut self, size: (u32, u32), seconds: f64) { self.accepted = Some(self.payload(size, seconds)); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frame_keys_follow_only_visible_dot_inputs() {
        let key = |mode, size, seconds| frame_key(mode, DotStyle::default(), size, seconds);
        assert_eq!(key(DotAnimation::Static, (800, 600), 0.0), key(DotAnimation::Static, (800, 600), 14.0));
        assert_ne!(key(DotAnimation::Wave, (800, 600), 0.0), key(DotAnimation::Wave, (800, 600), 0.1));
        assert_ne!(key(DotAnimation::Static, (800, 600), 0.0), key(DotAnimation::Static, (900, 600), 0.0));
        assert_eq!(key(DotAnimation::Cycle, (800, 600), 1.0), key(DotAnimation::Cycle, (800, 600), 257.0));
    }
    #[test]
    fn style_validation_and_frame_invalidation() {
        let style = DotStyle::default();
        assert!(style.validate().is_ok());
        let key = frame_key(DotAnimation::Static, style, (800, 600), 0.0);
        assert_eq!(key.len() * std::mem::size_of::<u32>(), 32);
        for changed in [DotStyle { brightness: 4.0, ..style }, DotStyle { bloom: 0.0, ..style },
            DotStyle { gradient_direction: 90.0, ..style }, DotStyle { gradient_animated: false, ..style }] {
            assert!(changed.validate().is_ok());
            assert_ne!(key, frame_key(DotAnimation::Static, changed, (800, 600), 0.0));
            assert_eq!(frame_key(DotAnimation::Static, changed, (800, 600), 0.0),
                frame_key(DotAnimation::Static, changed, (800, 600), 22.0));
        }
        for bad in [DotStyle { brightness: f32::NAN, ..style }, DotStyle { brightness: -0.1, ..style },
            DotStyle { bloom: 3.1, ..style }, DotStyle { gradient_direction: f32::INFINITY, ..style },
            DotStyle { gradient_direction: 360.1, ..style }] {
            assert!(bad.validate().is_err());
        }
    }
    #[test]
    fn alpha_and_animation_contract() {
        assert!(validate_mask(2, 2, &[0; 4], 4096).is_ok());
        assert!(validate_mask(0, 2, &[], 4096).is_err());
        assert!(validate_mask(2, 2, &[0; 3], 4096).is_err());
        assert!(validate_mask(4096, 4096, &[], 4096).is_err());
        for (name, mode) in [("cycle", DotAnimation::Cycle), ("wave", DotAnimation::Wave),
            ("scan", DotAnimation::Scan), ("ripple", DotAnimation::Ripple),
            ("orbit", DotAnimation::Orbit), ("static", DotAnimation::Static)] {
            assert_eq!(name.parse::<DotAnimation>().unwrap(), mode);
        }
        assert!("Wave".parse::<DotAnimation>().is_err());
    }
}
