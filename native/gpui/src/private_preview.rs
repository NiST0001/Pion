//! Shared CPU-only decoder for private, derived static RGBA PNG thumbnails.
use std::io::Cursor;

use image::{ColorType, ImageDecoder, codecs::png::PngDecoder};
use serde_json::Value;

const MAX_BYTES: usize = 96 * 1024;
pub(crate) const MAX_ENCODED: usize = MAX_BYTES.div_ceil(3) * 4;
const MAX_SIDE: u32 = 512;

#[derive(PartialEq, Eq)]
pub struct MediaPreview {
    pub width: u32,
    pub height: u32,
    /// Tightly packed RGBA8, exactly width * height * 4 bytes.
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for MediaPreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaPreview").field("width", &self.width).field("height", &self.height).finish_non_exhaustive()
    }
}

impl MediaPreview {
    /// GPUI's atlas consumes BGRA8. Move the raster rather than copying it.
    pub fn into_bgra(self) -> Option<image::RgbaImage> {
        let Self { width, height, mut rgba } = self;
        if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height)
            || rgba.len() != (width * height * 4) as usize { return None; }
        for pixel in rgba.chunks_exact_mut(4) { pixel.swap(0, 2); }
        image::RgbaImage::from_raw(width, height, rgba)
    }
}

// Canonical base64 and independent PNG container/CRC checks from the private
// draft thumbnail path (originally 9d038715:native/gpui/src/image_preview.rs).
fn base64(data: &str) -> Option<Vec<u8>> {
    if data.is_empty() || data.len() > MAX_ENCODED || data.len() % 4 != 0 { return None; }
    fn sextet(b: u8) -> Option<u8> { Some(match b {
        b'A'..=b'Z' => b - b'A', b'a'..=b'z' => b - b'a' + 26,
        b'0'..=b'9' => b - b'0' + 52, b'+' => 62, b'/' => 63, _ => return None,
    }) }
    let mut out = Vec::with_capacity(data.len() / 4 * 3);
    for (i, q) in data.as_bytes().chunks_exact(4).enumerate() {
        let last = i + 1 == data.len() / 4;
        let a = sextet(q[0])?;
        let b = sextet(q[1])?;
        out.push((a << 2) | (b >> 4));
        if q[2] == b'=' {
            if !last || q[3] != b'=' || b & 15 != 0 { return None; }
        } else {
            let c = sextet(q[2])?;
            out.push((b << 4) | (c >> 2));
            if q[3] == b'=' {
                if !last || c & 3 != 0 { return None; }
            } else {
                out.push((c << 6) | sextet(q[3])?);
            }
        }
    }
    (out.len() <= MAX_BYTES).then_some(out)
}

fn png_crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 { crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1)); }
    }
    !crc
}

fn preview_container(bytes: &[u8], width: u32, height: u32) -> Option<()> {
    if bytes.get(..8)? != b"\x89PNG\r\n\x1a\n" { return None; }
    let mut offset = 8usize;
    let mut idat = false;
    while offset < bytes.len() {
        let header = bytes.get(offset..offset.checked_add(8)?)?;
        let len = u32::from_be_bytes(header[..4].try_into().ok()?) as usize;
        let end = offset.checked_add(12)?.checked_add(len)?;
        let chunk = bytes.get(offset..end)?;
        let (body, crc) = chunk.split_at(chunk.len() - 4);
        if png_crc32(&body[4..]) != u32::from_be_bytes(crc.try_into().ok()?) { return None; }
        if offset == 8 {
            if &header[4..] != b"IHDR" || len != 13
                || u32::from_be_bytes(body[8..12].try_into().ok()?) != width
                || u32::from_be_bytes(body[12..16].try_into().ok()?) != height
                || body[16..] != [8, 6, 0, 0, 0]
            { return None; }
        } else {
            match &header[4..] {
                b"IDAT" => idat = true,
                b"IEND" => return (idat && len == 0 && end == bytes.len()).then_some(()),
                _ => return None, // includes animation, metadata and repeated IHDR
            }
        }
        offset = end;
    }
    None
}

/// Parsed shape/size, borrowing encoded bytes. Charge the page budget before
/// calling decode, including attempts that subsequently fail CRC or raster checks.
pub(crate) struct Thumbnail<'a> {
    width: u32,
    height: u32,
    data: &'a str,
}

impl<'a> Thumbnail<'a> {
    pub(crate) fn parse(value: &'a Value) -> Option<Self> {
        if value.as_object()?.len() != 4 || value["mimeType"].as_str()? != "image/png" { return None; }
        let width = u32::try_from(value["width"].as_u64()?).ok()?;
        let height = u32::try_from(value["height"].as_u64()?).ok()?;
        let data = value["data"].as_str()?;
        if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height)
            || data.is_empty() || data.len() > MAX_ENCODED || data.len() % 4 != 0 { return None; }
        Some(Self { width, height, data })
    }
    pub(crate) fn encoded_bytes(&self) -> usize { self.data.len() }
    pub(crate) fn raster_bytes(&self) -> usize { (self.width * self.height * 4) as usize }
    pub(crate) fn decode(&self) -> Option<MediaPreview> {
        let (width, height) = (self.width, self.height);
        let bytes = base64(self.data)?;
        preview_container(&bytes, width, height)?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(8 * 1024 * 1024);
        let decoder = PngDecoder::with_limits(Cursor::new(&bytes), limits).ok()?;
        let len = self.raster_bytes();
        if decoder.dimensions() != (width, height) || decoder.color_type() != ColorType::Rgba8
            || decoder.total_bytes() != len as u64 { return None; }
        let mut rgba = vec![0; len];
        decoder.read_image(&mut rgba).ok()?;
        Some(MediaPreview { width, height, rgba })
    }
}

pub fn decode_thumbnail(value: &Value) -> Option<MediaPreview> {
    Thumbnail::parse(value)?.decode()
}
