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
    view: wgpu::TextureView,
    width: u32,
    height: u32,
}

impl ImageBackground {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, width: u32, height: u32, rgba: &[u8]) -> Result<Self, String> {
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
        Ok(Self { texture, view, width, height })
    }

    pub(crate) fn view(&self) -> &wgpu::TextureView { &self.view }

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
