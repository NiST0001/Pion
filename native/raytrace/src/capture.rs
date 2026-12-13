//! Pixel readback helpers for offscreen renderer tests.
use std::{fs::OpenOptions, io::{BufWriter, Write}, path::Path};

pub(crate) fn layout(width: u32, height: u32) -> Result<(u32, u64), String> {
    if width == 0 || height == 0 { return Err("capture dimensions must be positive".into()); }
    let row = width.checked_mul(4).and_then(|v| v.checked_add(255)).map(|v| v & !255).ok_or("capture row overflow")?;
    let gpu = u64::from(row).checked_mul(u64::from(height)).ok_or("capture size overflow")?;
    let rgb = u64::from(width).checked_mul(u64::from(height)).and_then(|v| v.checked_mul(3)).ok_or("capture size overflow")?;
    gpu.checked_add(rgb).ok_or("capture size overflow")?;
    Ok((row, gpu))
}

pub(crate) fn rgb(data: &[u8], width: u32, height: u32, bgra: bool) -> Result<Vec<u8>, String> {
    let (row, bytes) = layout(width, height)?;
    if data.len() as u64 != bytes { return Err("capture readback size mismatch".into()); }
    let len = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(3)).ok_or("capture RGB overflow")?;
    let mut out = Vec::with_capacity(len);
    for y in 0..height as usize {
        for pixel in data[y * row as usize..y * row as usize + width as usize * 4].chunks_exact(4) {
            if bgra { out.extend_from_slice(&[pixel[2], pixel[1], pixel[0]]); }
            else { out.extend_from_slice(&pixel[..3]); }
        }
    }
    Ok(out)
}

pub(crate) fn write_ppm(path: &Path, width: u32, height: u32, pixels: &[u8], format: wgpu::TextureFormat, sequence: u64) -> Result<(), String> {
    let file = OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| format!("capture create: {e}"))?;
    let mut file = BufWriter::new(file);
    write!(file, "P6\n# surface {format:?} sequence {sequence}; sRGB encoded\n{width} {height}\n255\n").and_then(|_| file.write_all(pixels)).and_then(|_| file.flush()).map_err(|e| format!("capture write (partial file retained): {e}"))?;
    file.get_ref().sync_all().map_err(|e| format!("capture sync (file retained): {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn rows_and_channels() {
        assert_eq!(layout(1, 2).unwrap(), (256, 512));
        let mut input = vec![0; 512]; input[..4].copy_from_slice(&[1, 2, 3, 4]); input[256..260].copy_from_slice(&[5, 6, 7, 8]);
        assert_eq!(rgb(&input, 1, 2, true).unwrap(), [3, 2, 1, 7, 6, 5]);
        assert_eq!(rgb(&input, 1, 2, false).unwrap(), [1, 2, 3, 5, 6, 7]);
        assert_eq!(layout(16384, 16384).unwrap(), (65536, 1_073_741_824));
        assert!(layout(u32::MAX, 1).is_err());
    }
    #[test] fn render_sequence_header_and_no_overwrite() {
        let path = std::env::temp_dir().join(format!("pion-capture-test-{}-{:?}.ppm", std::process::id(), std::thread::current().id()));
        write_ppm(&path, 1, 1, &[1,2,3], wgpu::TextureFormat::Rgba8Unorm, 4294967297).unwrap();
        assert!(write_ppm(&path, 1, 1, &[0,0,0], wgpu::TextureFormat::Rgba8Unorm, 4294967298).is_err());
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(bytes, b"P6\n# surface Rgba8Unorm sequence 4294967297; sRGB encoded\n1 1\n255\n\x01\x02\x03".as_slice());
    }
}
