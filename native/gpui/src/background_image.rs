//! Explicit local development background; the source is never modified or bundled.
use std::{fs::File, io::{Cursor, Read}, path::Path};
use image::{ImageDecoder, ImageFormat, ImageReader, Limits};

pub struct DecodedBackground {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub fn load(path: &Path) -> Result<DecodedBackground, String> {
    const MAX_BYTES: u64 = 64 * 1024 * 1024;
    let file = File::open(path).map_err(|e| format!("background image open failed: {e}"))?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|e| format!("background image read failed: {e}"))?;
    if bytes.len() as u64 > MAX_BYTES { return Err("background image exceeds 64 MiB".into()); }
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()
        .map_err(|e| format!("background image format detection failed: {e}"))?;
    if !matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)) {
        return Err("background image must be PNG or JPEG".into());
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(|e| format!("background image decoder failed: {e}"))?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 16_000_000 {
        return Err("background image pixel count exceeds limit".into());
    }
    let rgba = image::DynamicImage::from_decoder(decoder)
        .map_err(|e| format!("background image decode failed: {e}"))?.into_rgba8().into_raw();
    Ok(DecodedBackground { width, height, rgba })
}
