//! Full-viewport procedural wallpapers and host-rasterized color SVG canvases.
use crate::landscape::{self, Landscape};

mod gallery;
pub use gallery::WallpaperGallery;

/// Identifies the authored SVG path. Both spellings install the same color canvas;
/// the host supplies any animation frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DotAnimation {
    Svg,
    /// Compatibility spelling for GPUI's SVG upload API.
    Dawn,
}

fn validate_color(width: u32, height: u32, rgba: &[u8], limit: u32) -> Result<u32, String> {
    let stride = width.checked_mul(4).ok_or("SVG canvas RGBA stride overflow")?;
    let bytes = u64::from(stride) * u64::from(height);
    if width == 0 || height == 0 || width > limit || height > limit
        || u64::try_from(rgba.len()).ok() != Some(bytes) {
        return Err("SVG canvas dimensions or RGBA byte count invalid".into());
    }
    Ok(stride)
}

fn validate_color_update(installed: wgpu::Extent3d, width: u32, height: u32, rgba: &[u8]) -> Result<u32, String> {
    if (width, height) != (installed.width, installed.height) {
        return Err("SVG background frame dimensions changed".into());
    }
    validate_color(width, height, rgba, installed.width.max(installed.height))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FrameKey {
    Svg([u32; 2]),
    Landscape([u32; 4]),
    DawnProcedural([u32; 8]),
}
impl FrameKey {
    fn clock(seconds: f64) -> u32 { (seconds.rem_euclid(256.0) as f32).to_bits() }
    fn new((width, height): (u32, u32), seconds: f64, seed: Option<u32>) -> Self {
        match seed {
            Some(seed) => {
                // Keep Dawn's original 32-byte uniform, including its reserved lane.
                Self::DawnProcedural([width, height, Self::clock(seconds), 10, seed, 0, 0, 0])
            }
            None => Self::Svg([width, height]),
        }
    }
    fn uniform_bytes(&self) -> &[u8] {
        match self {
            Self::Svg(words) => bytemuck::cast_slice(words),
            Self::Landscape(words) => bytemuck::cast_slice(words),
            Self::DawnProcedural(words) => bytemuck::cast_slice(words),
        }
    }
}

fn write_canvas(queue: &wgpu::Queue, canvas: &wgpu::Texture, rgba: &[u8], size: wgpu::Extent3d, stride: u32) {
    queue.write_texture(canvas.as_image_copy(), rgba, wgpu::TexelCopyBufferLayout {
        offset: 0, bytes_per_row: Some(stride), rows_per_image: Some(size.height),
    }, size);
}

enum DotSource {
    Svg(wgpu::Texture),
    Landscape { canvas: wgpu::Texture, scene: Landscape },
    DawnProcedural { seed: u32 },
}

pub(crate) struct DotMatrix {
    source: DotSource,
    uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
    accepted: Option<FrameKey>,
}
impl DotMatrix {
    pub(crate) fn new_svg(device: &wgpu::Device, queue: &wgpu::Queue, width: u32, height: u32,
        rgba: &[u8]) -> Result<Self, String> {
        let stride = validate_color(width, height, rgba, device.limits().max_texture_dimension_2d)?;
        let canvas = Self::canvas(device, queue, width, height, stride, rgba, wgpu::TextureFormat::Rgba8UnormSrgb);
        Ok(Self::new_fullscreen(device, DotSource::Svg(canvas)))
    }
    pub(crate) fn new_landscape(device: &wgpu::Device, queue: &wgpu::Queue, scene: Landscape) -> Self {
        let width = landscape::STRIDE as u32;
        let canvas = Self::canvas(device, queue, width, landscape::H as u32, width * 4,
            bytemuck::cast_slice(&scene.plate()), wgpu::TextureFormat::Rgba8Unorm);
        Self::new_fullscreen(device, DotSource::Landscape { canvas, scene })
    }
    fn canvas(device: &wgpu::Device, queue: &wgpu::Queue, width: u32, height: u32, stride: u32,
        rgba: &[u8], format: wgpu::TextureFormat) -> wgpu::Texture {
        let canvas = Self::empty_canvas(device, width, height, format);
        write_canvas(queue, &canvas, rgba, canvas.size(), stride);
        canvas
    }
    fn empty_canvas(device: &wgpu::Device, width: u32, height: u32, format: wgpu::TextureFormat) -> wgpu::Texture {
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("background-canvas"), size,
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[],
        })
    }
    pub(crate) fn new_dawn_procedural(device: &wgpu::Device, seed: u32) -> Self {
        Self::new_fullscreen(device, DotSource::DawnProcedural { seed })
    }
    pub(crate) fn update_svg(&self, queue: &wgpu::Queue, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
        let DotSource::Svg(canvas) = &self.source else { return Err("SVG background unavailable".into()); };
        let size = canvas.size();
        let stride = validate_color_update(size, width, height, rgba)?;
        write_canvas(queue, canvas, rgba, size, stride);
        Ok(())
    }
    fn new_fullscreen(device: &wgpu::Device, source: DotSource) -> Self {
        Self::for_format(device, source, wgpu::TextureFormat::Rgba16Float)
    }
    fn for_format(device: &wgpu::Device, source: DotSource, format: wgpu::TextureFormat) -> Self {
        let (label, shader, view, uniform_size) = match &source {
            DotSource::Svg(canvas) => ("svg-background", include_str!("shaders/dot_matrix.wgsl"),
                Some(canvas.create_view(&Default::default())), 8),
            DotSource::Landscape { canvas, .. } => ("landscape", include_str!("shaders/landscape.wgsl"),
                Some(canvas.create_view(&Default::default())), 16),
            DotSource::DawnProcedural { .. } => ("dawn-procedural", include_str!("shaders/dawn_procedural.wgsl"), None, 32),
        };
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label), size: uniform_size, mapped_at_creation: false,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let visibility = if matches!(source, DotSource::Landscape { .. }) {
            wgpu::ShaderStages::VERTEX_FRAGMENT
        } else {
            wgpu::ShaderStages::FRAGMENT
        };
        let mut bindings = vec![wgpu::BindGroupLayoutEntry { binding: 0, visibility,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None }];
        let mut entries = vec![wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }];
        if let Some(view) = &view {
            bindings.push(wgpu::BindGroupLayoutEntry { binding: 1, visibility,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None });
            entries.push(wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(view) });
        }
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(label), entries: &bindings,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label), layout: &layout, entries: &entries,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label), source: wgpu::ShaderSource::Wgsl(shader.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label), bind_group_layouts: &[Some(&layout)], immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label), layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs"), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })] }),
            primitive: Default::default(), depth_stencil: None, multisample: Default::default(), multiview_mask: None, cache: None,
        });
        Self { source, uniform, group, pipeline, accepted: None }
    }
    pub(crate) fn is_procedural(&self) -> bool { !matches!(self.source, DotSource::Svg(_)) }
    pub(crate) fn set_dawn_procedural_seed(&mut self, seed: u32) -> Result<bool, String> {
        let DotSource::DawnProcedural { seed: current } = &mut self.source else {
            return Err("procedural Dawn background unavailable".into());
        };
        if *current == seed { return Ok(false); }
        *current = seed;
        self.accepted = None;
        Ok(true)
    }
    fn payload(&self, size: (u32, u32), seconds: f64) -> FrameKey {
        match &self.source {
            DotSource::DawnProcedural { seed } => FrameKey::new(size, seconds, Some(*seed)),
            DotSource::Svg(_) => FrameKey::new(size, seconds, None),
            DotSource::Landscape { scene, .. } => FrameKey::Landscape([
                size.0, size.1, FrameKey::clock(seconds), *scene as u32,
            ]),
        }
    }
    pub(crate) fn dirty(&self, size: (u32, u32), seconds: f64) -> bool {
        self.accepted != Some(self.payload(size, seconds))
    }
    pub(crate) fn encode(&self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView, size: (u32, u32), seconds: f64,
        timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        queue.write_buffer(&self.uniform, 0, self.payload(size, seconds).uniform_bytes());
        self.draw(encoder, target, timestamp_writes);
    }
    fn draw(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView,
        timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("dot-matrix-background"), timestamp_writes,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target, depth_slice: None, resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })], ..Default::default()
        });
        // The overlook draws its falling leaves after the backdrop in the same draw.
        let instances = match self.source {
            DotSource::Landscape { scene: Landscape::Watch, .. } => 1 + landscape::FALLING_LEAVES,
            _ => 1,
        };
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.draw(0..3, 0..instances);
    }
    pub(crate) fn accept(&mut self, size: (u32, u32), seconds: f64) { self.accepted = Some(self.payload(size, seconds)); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svg_canvas_dimensions_and_frame_keys() {
        assert_eq!(validate_color(2, 2, &[255; 16], 4096), Ok(8));
        for (width, height, bytes, limit) in [(0, 2, 0, 4096), (2, 2, 15, 4096),
            (2, 2, 16, 1), (4096, 4096, 0, 4096), (u32::MAX, u32::MAX, 0, u32::MAX)] {
            assert!(validate_color(width, height, &vec![0; bytes], limit).is_err());
        }
        let key = FrameKey::new((1600, 900), 0., None);
        assert_eq!(key, FrameKey::Svg([1600, 900]));
        assert_eq!(key.uniform_bytes().len(), 8);
        assert_eq!(key, FrameKey::new((1600, 900), 12., None));
        assert_ne!(key, FrameKey::new((900, 1600), 0., None));
    }
    #[test]
    fn svg_upload_requires_the_installed_color_extent() {
        let size = wgpu::Extent3d { width: 3, height: 2, depth_or_array_layers: 1 };
        assert_eq!(validate_color_update(size, 3, 2, &[0; 24]), Ok(12));
        assert!(validate_color_update(size, 2, 3, &[0; 24]).is_err());
        assert!(validate_color_update(size, 3, 2, &[0; 23]).is_err());
        assert!(validate_color_update(size, 3, 2, &[0; 25]).is_err());
    }
    #[test]
    fn dawn_procedural_key_keeps_the_raw_seed_and_wrapped_clock() {
        let key = |size, seconds, seed| FrameKey::new(size, seconds, Some(seed));
        let size = (1600, 900);
        let seed = 0xdead_beef;
        let initial = key(size, 1.0, seed);
        assert_eq!(initial, FrameKey::DawnProcedural([1600, 900, 1.0_f32.to_bits(), 10, seed, 0, 0, 0]));
        assert_eq!(initial.uniform_bytes().len(), 32);
        assert_eq!(initial, key(size, 257.0, seed));
        assert_ne!(initial, key(size, 1.1, seed));
        assert_ne!(initial, key((900, 1600), 1.0, seed));
        assert_ne!(initial, key(size, 1.0, 619));
        assert_ne!(key(size, 0.0, 0), FrameKey::new(size, 0.0, None));
    }
}
