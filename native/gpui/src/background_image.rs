//! Explicit local development background; the source is never modified or bundled.
use std::path::Path;
use image::{ImageDecoder, ImageReader};

pub struct DecodedBackground {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub fn load(path: &Path) -> Result<DecodedBackground, String> {
    let mut reader = ImageReader::open(path)
        .map_err(|e| format!("background image open failed: {e}"))?
        .with_guessed_format()
        .map_err(|e| format!("background image format detection failed: {e}"))?;
    reader.no_limits();
    let decoder = reader.into_decoder().map_err(|e| format!("background image decoder failed: {e}"))?;
    let (width, height) = decoder.dimensions();
    let rgba = image::DynamicImage::from_decoder(decoder)
        .map_err(|e| format!("background image decode failed: {e}"))?.into_rgba8().into_raw();
    Ok(DecodedBackground { width, height, rgba })
}
