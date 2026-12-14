//! One set of stills for Appearance. Record on the background executor with
//! mapped-at-creation uploads, so leaving the window can discard *unsubmitted* work.
use super::{DotMatrix, DotSource, Landscape, landscape};
use wgpu::util::DeviceExt;

pub struct WallpaperGallery {
    commands: wgpu::CommandBuffer,
    pixels: wgpu::Buffer,
}

impl WallpaperGallery {
    pub const SIZE: (u32, u32) = (512, 288);
    pub const FRAME_BYTES: usize = (Self::SIZE.0 * Self::SIZE.1 * 4) as usize;

    /// Frames are packed BGRA8 sRGB, Dawn followed by Landscape::ALL.
    pub fn prepare(device: &wgpu::Device, seed: u32) -> Self {
        let (width, height) = Self::SIZE;
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let label = Some("appearance wallpaper gallery");
        let format = wgpu::TextureFormat::Bgra8UnormSrgb;
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let pixels = device.create_buffer(&wgpu::BufferDescriptor {
            label,
            size: (Self::FRAME_BYTES * (1 + Landscape::ALL.len())) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let upload = |contents: &[u8]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label,
                contents,
                usage: wgpu::BufferUsages::COPY_SRC,
            })
        };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label });
        let dawn = DotMatrix::for_format(device, DotSource::DawnProcedural { seed }, format);
        let canvas = DotMatrix::empty_canvas(
            device,
            landscape::STRIDE as u32,
            landscape::H as u32,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let mut city = DotMatrix::for_format(device, DotSource::Landscape { canvas, scene: Landscape::Trail }, format);
        for (i, next) in std::iter::once(None).chain(Landscape::ALL.map(Some)).enumerate() {
            let dots = if let Some(next) = next {
                let DotSource::Landscape { canvas, scene } = &mut city.source else { unreachable!() };
                *scene = next;
                let plate = upload(bytemuck::cast_slice(&next.plate()));
                let layout = wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(canvas.width() * 4),
                    rows_per_image: None,
                };
                encoder.copy_buffer_to_texture(
                    wgpu::TexelCopyBufferInfo { buffer: &plate, layout },
                    canvas.as_image_copy(),
                    canvas.size(),
                );
                &city
            } else {
                &dawn
            };
            let params = upload(dots.payload(Self::SIZE, 0.).uniform_bytes());
            encoder.copy_buffer_to_buffer(&params, 0, &dots.uniform, 0, params.size());
            dots.draw(&mut encoder, &view, None);
            let layout = wgpu::TexelCopyBufferLayout {
                offset: (i * Self::FRAME_BYTES) as u64,
                bytes_per_row: Some(width * 4),
                rows_per_image: None,
            };
            encoder.copy_texture_to_buffer(
                target.as_image_copy(),
                wgpu::TexelCopyBufferInfo { buffer: &pixels, layout },
                size,
            );
        }
        Self { commands: encoder.finish(), pixels }
    }

    /// The caller submits on the owner thread and runs the returned wait on its executor.
    pub(crate) fn submit<W>(
        self,
        queue: &wgpu::Queue,
        wait: W,
    ) -> impl FnOnce() -> Result<Vec<u8>, String> + Send + use<W>
    where
        W: FnOnce(wgpu::SubmissionIndex) -> Result<(), String> + Send + 'static,
    {
        let submission = queue.submit([self.commands]);
        let pixels = self.pixels;
        let (tx, rx) = std::sync::mpsc::channel();
        pixels.map_async(wgpu::MapMode::Read, .., move |result| {
            let _ = tx.send(result);
        });
        move || {
            wait(submission)?;
            rx.recv().map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
            let data = pixels.get_mapped_range(..).map_err(|e| e.to_string())?.to_vec();
            pixels.unmap();
            Ok(data)
        }
    }
}
