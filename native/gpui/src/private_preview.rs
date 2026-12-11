//! Shared CPU-only decoder for private, derived static RGBA PNG thumbnails.
use std::io::Cursor;

use image::ImageFormat;
use serde_json::Value;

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
        if rgba.len() != (width as usize).checked_mul(height as usize)?.checked_mul(4)? { return None; }
        for pixel in rgba.chunks_exact_mut(4) { pixel.swap(0, 2); }
        image::RgbaImage::from_raw(width, height, rgba)
    }
}

// Decode transport bytes once; the image codec owns PNG parsing.
fn base64(data: &str) -> Option<Vec<u8>> {
    if data.is_empty() || data.len() % 4 != 0 { return None; }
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
            if !last || q[3] != b'=' { return None; }
        } else {
            let c = sextet(q[2])?;
            out.push((b << 4) | (c >> 2));
            if q[3] == b'=' {
                if !last { return None; }
            } else {
                out.push((c << 6) | sextet(q[3])?);
            }
        }
    }
    Some(out)
}

/// Parsed shape/size, borrowing encoded bytes until the normal PNG decode.
pub(crate) struct Thumbnail<'a> {
    width: u32,
    height: u32,
    data: &'a str,
}

impl<'a> Thumbnail<'a> {
    pub(crate) fn parse(value: &'a Value) -> Option<Self> {
        if value["mimeType"].as_str()? != "image/png" { return None; }
        let width = u32::try_from(value["width"].as_u64()?).ok()?;
        let height = u32::try_from(value["height"].as_u64()?).ok()?;
        let data = value["data"].as_str()?;
        if width == 0 || height == 0 || data.is_empty() { return None; }
        (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
        Some(Self { width, height, data })
    }
    pub(crate) fn decode(&self) -> Option<MediaPreview> {
        let (width, height) = (self.width, self.height);
        let bytes = base64(self.data)?;
        let mut reader = image::ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Png);
        reader.no_limits();
        let decoded = reader.decode().ok()?;
        if (decoded.width(), decoded.height()) != (width, height) { return None; }
        let rgba = decoded.into_rgba8().into_raw();
        Some(MediaPreview { width, height, rgba })
    }
}

pub fn decode_thumbnail(value: &Value) -> Option<MediaPreview> {
    Thumbnail::parse(value)?.decode()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_transport_has_no_second_frame_or_object_size_gate() {
        let data = "AAAA".repeat(262_145);
        assert_eq!(base64(&data).unwrap().len(), 786_435);
        let value = serde_json::json!({"mimeType":"image/png", "width":2048, "height":2048,
            "data":data, "future":{"opaque":true}});
        assert!(Thumbnail::parse(&value).is_some());
        assert!(base64("AA?=").is_none());
        assert!(base64("AA==AAAA").is_none());
    }
}
