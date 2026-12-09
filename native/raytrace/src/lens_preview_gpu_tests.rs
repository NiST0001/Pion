// Shared headless fixture for the active Screen renderer and finite direct-light AA.
use super::{finish_hardware_fixture, lens_hardware_fixture, Renderer};
use crate::glass_surface::GlassSurface;
use crate::panel::{Control, PanelDraw, PanelEdit};
use crate::ui_material::{UiLight, UiLightShape};

const W: u32 = 128;
const H: u32 = 64;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

include!("lens_front_core_gpu_tests.rs");

fn edit(r: &mut Renderer, control: Control, value: f32) {
    r.apply_panel_edit(PanelEdit::scalar(control, value)).unwrap();
}
fn media(f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> { media_at(W, H, f) }
fn media_at(width: u32, height: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    (0..width * height).flat_map(|i| f(i % width, i / width)).collect()
}
fn unknown(context: &str) -> ! {
    eprintln!("LENS {context}: completion unknown; retaining GPU owners");
    loop { std::thread::park(); }
}
fn readback(r: &Renderer, size: usize, encode: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::Buffer)) -> Vec<u8> {
    let scope = r.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let buffer = r.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("lens preview readback"), size: size as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false,
    });
    let mut encoder = r.device.create_command_encoder(&Default::default());
    encode(&mut encoder, &buffer);
    r.queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |result| { let _ = tx.send(result); });
    if let Err(e) = r.device.poll(wgpu::PollType::wait_indefinitely()) { unknown(&e.to_string()); }
    if let Some(error) = pollster::block_on(scope.pop()) { panic!("lens readback validation: {error}"); }
    rx.recv().expect("lens readback callback missing after completion").expect("lens map failed");
    let mapped = buffer.get_mapped_range(..).unwrap();
    let bytes = mapped.to_vec();
    drop(mapped);
    buffer.unmap();
    bytes
}
fn copy_display(encoder: &mut wgpu::CommandEncoder, dst: &wgpu::Buffer, src: &wgpu::Texture, stride: u32) {
    let size = src.size();
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: src, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo { buffer: dst, layout: wgpu::TexelCopyBufferLayout {
            offset: 0, bytes_per_row: Some(stride), rows_per_image: Some(size.height),
        } }, size,
    );
}
fn lane(p: &[u8], c: usize) -> f32 { f32::from_ne_bytes(p[4*c..4*c+4].try_into().unwrap()) }
struct Frame {
    rgba: Vec<u8>, guide: Vec<[f32; 4]>, bytes: Vec<u8>, hdr: Vec<[f32; 4]>, reflected: Vec<[f32; 4]>,
}
struct Probe {
    target: wgpu::Texture, view: wgpu::TextureView, unpack: wgpu::ComputePipeline,
    unpacked: wgpu::Buffer, inputs: wgpu::BindGroup,
}
impl Probe {
    fn new(r: &Renderer) -> Self {
        let size = r.frame.hdr.size();
        Self::with_target(r, size.width, size.height)
    }
    fn with_target(r: &Renderer, width: u32, height: u32) -> Self {
        let raster = r.frame.hdr.size();
        let n = (raster.width * raster.height) as usize;
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let target = r.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lens preview offscreen"), size, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format: FORMAT, view_formats: &[],
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        });
        let view = target.create_view(&Default::default());
        // Read production texture bindings without adding COPY_SRC usage.
        let shader = r.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lens test HDR readback"), source: wgpu::ShaderSource::Wgsl(r#"
@group(0) @binding(0) var composite: texture_2d<f32>;
@group(0) @binding(1) var reflected: texture_2d<f32>;
@group(0) @binding(2) var guide: texture_2d<f32>;
@group(0) @binding(3) var<storage, read_write> pixels: array<vec4f>;
@compute @workgroup_size(8,8) fn unpack(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(composite);
    if (any(id.xy >= size)) { return; }
    let i = id.y * size.x + id.x;
    pixels[i] = textureLoad(guide, vec2i(id.xy), 0);
    pixels[size.x * size.y + i] = textureLoad(composite, vec2i(id.xy), 0);
    pixels[2u * size.x * size.y + i] = textureLoad(reflected, vec2i(id.xy), 0);
}"#.into()),
        });
        let mut entries: Vec<_> = (0..3).map(|binding| wgpu::BindGroupLayoutEntry {
            binding, visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2, multisampled: false,
            }, count: None,
        }).collect();
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 3, visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: false }, has_dynamic_offset: false, min_binding_size: None,
            }, count: None,
        });
        let inputs_layout = r.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lens readback inputs"), entries: &entries,
        });
        let layout = r.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lens readback layout"), bind_group_layouts: &[Some(&inputs_layout)], immediate_size: 0,
        });
        let unpack = r.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("lens test HDR readback"), layout: Some(&layout), module: &shader,
            entry_point: Some("unpack"), compilation_options: Default::default(), cache: None,
        });
        let unpacked = r.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lens test unpacked HDR and guide"), size: (48 * n) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false,
        });
        let hdr_view = r.frame.hdr.create_view(&Default::default());
        let reflection_view = r.frame.reflected.create_view(&Default::default());
        let guide_view = r.frame.guide.create_view(&Default::default());
        let inputs = r.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lens test HDR inputs"), layout: &inputs_layout, entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&hdr_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&reflection_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&guide_view) },
                wgpu::BindGroupEntry { binding: 3, resource: unpacked.as_entire_binding() },
            ],
        });
        Self { target, view, unpack, unpacked, inputs }
    }
    fn draw(&self, r: &mut Renderer, label: &str) -> Frame { self.draw_with(r, label, 1.0, false) }
    fn draw_with(&self, r: &mut Renderer, label: &str, scale: f32, forced_colors: bool) -> Frame {
        if let Err(error) = r.render_into(false, &PanelDraw::default(), scale, forced_colors, &self.target, &self.view) {
            if r.finish().is_err() { unknown(&error); }
            panic!("{label}: {error}");
        }
        let size = self.target.size();
        let raster = r.frame.hdr.size();
        let n = (raster.width * raster.height) as usize;
        let alignment = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let stride = (4 * size.width).div_ceil(alignment) * alignment;
        let display_end = (stride * size.height) as usize;
        let raw = readback(r, display_end + 48 * n, |encoder, dst| {
            copy_display(encoder, dst, &self.target, stride);
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&self.unpack);
                pass.set_bind_group(0, &self.inputs, &[]);
                pass.dispatch_workgroups(raster.width.div_ceil(8), raster.height.div_ceil(8), 1);
            }
            encoder.copy_buffer_to_buffer(&self.unpacked, 0, dst, display_end as u64, (48 * n) as u64);
        });
        if !forced_colors { assert!(!r.needs_frame(false), "{label}: static frame failed to settle"); }
        let (display, optics) = raw.split_at(display_end);
        let rgba: Vec<u8> = display.chunks_exact(stride as usize)
            .flat_map(|row| row[..4 * size.width as usize].iter().copied()).collect();
        let vec4 = |start: usize| optics[start*n..(start+16)*n].chunks_exact(16)
            .map(|p| std::array::from_fn(|c| lane(p, c))).collect();
        let mut bytes = rgba.clone();
        bytes.extend_from_slice(optics);
        Frame { rgba, guide: vec4(0), hdr: vec4(16), reflected: vec4(32), bytes }
    }
}
fn idx(x: u32, y: u32) -> usize { (y * W + x) as usize }
fn no_reflection(frame: &Frame, label: &str) {
    assert!(frame.reflected.iter().all(|p| p[..3] == [0.0; 3]), "{label}: reflection remains");
}
fn linear_pixel(frame: &Frame, width: u32, x: u32, y: u32) -> [f32; 3] {
    let i = (4 * (y * width + x)) as usize;
    std::array::from_fn(|c| pion_ui::color::srgb_to_linear(frame.rgba[i+c] as f32 / 255.0))
}
