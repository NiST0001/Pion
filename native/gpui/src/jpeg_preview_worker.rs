//! Private bytes-only image helper, dispatched before application/GPUI setup.
//! stdin: BE u32 source length + image bytes + EOF.
//! stdout: PJP1 + BE u32 source length/width/height/PNG length + PNG + EOF.
//! The parent owns process/stdio completion. Original bytes stay private.
//! Decode and EXIF handling use the existing image crate, with its normal codec
//! compatibility. No custom JPEG entropy parser or source dimension ceiling.
use std::io::{Read, Write};
use image::{ImageDecoder, ImageEncoder};

const SOURCE_BYTES: usize = 8 * 1024 * 1024;
const PNG_BYTES: usize = 96 * 1024;
const SIDE: u32 = 512;
type Result<T> = std::result::Result<T, &'static str>;

#[cfg(target_os = "linux")]
fn resource_limits() -> Result<()> {
    // Existing isolated-process bounds cover decoder scratch and metadata too.
    for (resource, value) in [
        (libc::RLIMIT_AS, 768 * 1024 * 1024u64),
        (libc::RLIMIT_CPU, 8), (libc::RLIMIT_CORE, 0),
        (libc::RLIMIT_FSIZE, 0),
    ] {
        let limit = libc::rlimit { rlim_cur: value as libc::rlim_t, rlim_max: value as libc::rlim_t };
        // SAFETY: initialized limit, applied only to this helper process.
        if unsafe { libc::setrlimit(resource, &limit) } != 0 { return Err("resource limit"); }
    }
    Ok(())
}
#[cfg(not(target_os = "linux"))]
fn resource_limits() -> Result<()> { Err("unsupported resource limits") }

fn svg_image(bytes: &[u8]) -> Result<image::DynamicImage> {
    let source = std::str::from_utf8(bytes).map_err(|_| "unsupported image format")?;
    crate::svg_source::validate_svg(source).map_err(|_| "SVG resource")?;
    let renderer = gpui::SvgRenderer::new(std::sync::Arc::new(()));
    let parsed = renderer.parse_svg(bytes).map_err(|_| "SVG parser")?;
    let raster = renderer.render_parsed(&parsed, gpui::SvgSize::Size(gpui::size(
        gpui::DevicePixels(SIDE as i32), gpui::DevicePixels(SIDE as i32),
    ))).map_err(|_| "SVG raster")?;
    let size = raster.size(0);
    let mut rgba = raster.as_bytes(0).ok_or("SVG pixels")?.to_vec();
    for pixel in rgba.chunks_exact_mut(4) { pixel.swap(0, 2); }
    let image = image::RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, rgba).ok_or("SVG pixels")?;
    Ok(image::DynamicImage::ImageRgba8(image))
}

fn thumbnail(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    if bytes.is_empty() || bytes.len() > SOURCE_BYTES { return Err("input budget"); }
    let image = match image::guess_format(bytes) {
        Ok(format) => decode_raster(bytes, format)?,
        Err(_) => svg_image(bytes)?,
    };
    encode_thumbnail(image)
}

fn decode_raster(bytes: &[u8], format: image::ImageFormat) -> Result<image::DynamicImage> {
    if !matches!(format, image::ImageFormat::Png | image::ImageFormat::Jpeg
        | image::ImageFormat::Bmp | image::ImageFormat::Gif | image::ImageFormat::Ico
        | image::ImageFormat::Tiff | image::ImageFormat::WebP) {
        return Err("unsupported image format");
    }
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    // The original attachment contract bounds encoded bytes. Keep source sizes
    // accepted by the codec; isolated process resources bound actual allocation.
    reader.no_limits();
    let mut decoder = reader.into_decoder().map_err(|_| "image decoder")?;
    let orientation = decoder.orientation().map_err(|_| "image orientation")?;
    // Animated rasters use the decoder's first/default frame; TIFF uses its
    // first image, and ICO follows the existing decoder's entry selection.
    let mut image = image::DynamicImage::from_decoder(decoder).map_err(|_| "image decode")?;
    image.apply_orientation(orientation);
    Ok(image)
}

fn encode_thumbnail(image: image::DynamicImage) -> Result<(u32, u32, Vec<u8>)> {
    let width = image.width(); let height = image.height();
    if width == 0 || height == 0 { return Err("dimensions"); }
    let largest = width.max(height);
    let (w, h) = if largest <= SIDE { (width, height) }
        else { (((u64::from(width) * u64::from(SIDE) / u64::from(largest)) as u32).max(1),
            ((u64::from(height) * u64::from(SIDE) / u64::from(largest)) as u32).max(1)) };
    // Independent RGBA8 projection, with no source metadata or ICC transform.
    let source = image.to_rgba8();
    let mut rgba = vec![0; w as usize * h as usize * 4];
    for y in 0..h { for x in 0..w {
        let sx = (u64::from(x) * u64::from(width) / u64::from(w)) as u32;
        let sy = (u64::from(y) * u64::from(height) / u64::from(h)) as u32;
        let offset = ((y * w + x) * 4) as usize;
        rgba[offset..offset + 4].copy_from_slice(&source.get_pixel(sx, sy).0);
    } }
    struct Bounded(Vec<u8>);
    impl Write for Bounded {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            if b.len() > PNG_BYTES.saturating_sub(self.0.len()) { return Err(std::io::ErrorKind::OutOfMemory.into()); }
            self.0.extend_from_slice(b); Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    let mut png = Bounded(Vec::new());
    image::codecs::png::PngEncoder::new(&mut png).write_image(&rgba, w, h, image::ExtendedColorType::Rgba8)
        .map_err(|_| "PNG encode or budget")?;
    // The encoder finishes on Drop; check successful finalization as well.
    if !png.0.ends_with(&[0,0,0,0,b'I',b'E',b'N',b'D',0xae,0x42,0x60,0x82]) { return Err("PNG finalization"); }
    Ok((w, h, png.0))
}

pub fn run_stdio() -> Result<()> {
    resource_limits()?;
    let mut input = std::io::stdin().lock();
    let mut size = [0; 4];
    input.read_exact(&mut size).map_err(|_| "input length")?;
    let size = u32::from_be_bytes(size) as usize;
    if size == 0 || size > SOURCE_BYTES { return Err("input budget"); }
    let mut bytes = vec![0; size];
    input.read_exact(&mut bytes).map_err(|_| "input")?;
    let mut suffix = [0];
    if input.read(&mut suffix).map_err(|_| "input EOF")? != 0 { return Err("input suffix"); }
    let (width, height, png) = thumbnail(&bytes)?;
    let mut output = std::io::stdout().lock();
    output.write_all(b"PJP1").map_err(|_| "output")?;
    for field in [size as u32, width, height, png.len() as u32] {
        output.write_all(&field.to_be_bytes()).map_err(|_| "output")?;
    }
    output.write_all(&png).map_err(|_| "output")?;
    output.flush().map_err(|_| "output")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standalone_svg_uses_existing_renderer_and_keeps_resources_private() {
        let source = br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><defs><path id="shape" d="M0 0H40V20H0Z"/></defs><use href="#shape" fill="#4080ff"/></svg>"##;
        let (width, height, png) = thumbnail(source).expect("standalone SVG preview");
        assert_eq!((width, height), (512, 256));
        assert!(png.len() <= PNG_BYTES);
        assert!(thumbnail(br#"<svg xmlns="http://www.w3.org/2000/svg"><image href="file:///private.png"/></svg>"#).is_err());
    }

    #[test]
    fn existing_raster_codecs_share_the_private_png_wire_format() {
        let source = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            4, 2, image::Rgba([20, 80, 160, 255])));
        for format in [image::ImageFormat::Png, image::ImageFormat::Jpeg,
            image::ImageFormat::Bmp, image::ImageFormat::Gif, image::ImageFormat::Ico,
            image::ImageFormat::Tiff, image::ImageFormat::WebP] {
            let mut bytes = std::io::Cursor::new(Vec::new());
            // ICO embeds a PNG; its decoder requires that PNG to be RGBA8.
            let encoded = if format == image::ImageFormat::Ico {
                source.write_to(&mut bytes, format)
            } else {
                source.to_rgb8().write_to(&mut bytes, format)
            };
            encoded.unwrap_or_else(|err| panic!("{format:?} fixture encoder: {err}"));
            let (width, height, png) = thumbnail(bytes.get_ref())
                .unwrap_or_else(|err| panic!("{format:?} raster preview: {err}"));
            assert_eq!((width, height), (4, 2), "{format:?} preview dimensions");
            assert!(png.len() <= PNG_BYTES, "{format:?} preview exceeds PNG budget");
            let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
                .unwrap_or_else(|err| panic!("{format:?} derived PNG decode: {err}"));
            assert_eq!((decoded.width(), decoded.height()), (width, height), "{format:?} derived PNG dimensions");
        }
    }

    #[test]
    fn original_attachment_dimensions_are_scaled_without_migration_ceilings() {
        for (width, height) in [(5000, 1), (4097, 4097)] {
            let source = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
                width, height, image::Rgba([20, 80, 160, 255])));
            let mut bytes = std::io::Cursor::new(Vec::new());
            source.write_to(&mut bytes, image::ImageFormat::Png).expect("source PNG");
            assert!(bytes.get_ref().len() <= SOURCE_BYTES);
            let (w, h, _) = thumbnail(bytes.get_ref()).expect("large source preview");
            assert_eq!(w.max(h), SIDE);
        }
    }
}
