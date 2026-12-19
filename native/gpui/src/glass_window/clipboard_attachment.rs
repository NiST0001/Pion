//! Rich clipboard payloads for the focused composer. Validation and import
//! happen in the existing private attachment lane.
use std::path::PathBuf;

pub(crate) enum PastePayload {
    Files(Vec<PathBuf>),
    Image { mime: &'static str, bytes: Vec<u8> },
}

#[cfg(target_os = "linux")]
pub(super) fn media_payload(paste: gpui_linux::ComposerPaste) -> Option<PastePayload> {
    match paste {
        gpui_linux::ComposerPaste::Files(paths)
            if !paths.is_empty() => Some(PastePayload::Files(paths)),
        gpui_linux::ComposerPaste::Image { mime: mime @ ("image/png" | "image/jpeg"), bytes }
            if !bytes.is_empty() => Some(PastePayload::Image { mime, bytes }),
        _ => None,
    }
}

// Select one representation per paste. ClipboardItem::text() joins all strings
// and falls back to formatting file paths, which the terminal must not do.
pub(crate) fn desktop_entry(item: gpui::ClipboardItem, rich: bool) -> Option<gpui::ClipboardEntry> {
    use gpui::{ClipboardEntry as Entry, ImageFormat};
    item.into_entries().filter_map(|entry| {
        let rank = match &entry {
            Entry::ExternalPaths(paths) if rich && !paths.paths().is_empty() => 0,
            Entry::Image(image) if rich && !image.bytes.is_empty() => match image.format {
                ImageFormat::Png => 1,
                ImageFormat::Jpeg => 2,
                ImageFormat::Bmp | ImageFormat::Tiff => 3,
                _ => return None,
            },
            Entry::String(text) if !text.text.is_empty() => 4,
            _ => return None,
        };
        Some((rank, entry))
    }).min_by_key(|(rank, _)| *rank).map(|(_, entry)| match entry {
        Entry::String(text) if !cfg!(target_os = "linux") && text.text.contains("\r\n") =>
            Entry::from(text.text.replace("\r\n", "\n")),
        entry => entry,
    })
}

#[cfg(any(test, not(target_os = "linux")))]
pub(super) fn desktop_media(entry: gpui::ClipboardEntry) -> Option<PastePayload> {
    use gpui::{ClipboardEntry as Entry, ImageFormat};
    let image = match entry {
        Entry::ExternalPaths(paths) => return Some(PastePayload::Files(paths.0.into_vec())),
        Entry::Image(image) => image,
        Entry::String(_) => return None,
    };
    // Native Windows DIBs arrive wrapped as BMP; AppKit can supply TIFF.
    // Keep PNG/JPEG byte-exact and only transcode those native rasters.
    let format = match image.format {
        ImageFormat::Png | ImageFormat::Jpeg => return Some(PastePayload::Image {
            mime: image.format.mime_type(), bytes: image.bytes,
        }),
        ImageFormat::Bmp => image::ImageFormat::Bmp,
        ImageFormat::Tiff => image::ImageFormat::Tiff,
        _ => return None,
    };
    let raster = image::load_from_memory_with_format(&image.bytes, format).ok()?;
    let mut encoded = std::io::Cursor::new(Vec::new());
    raster.write_to(&mut encoded, image::ImageFormat::Png).ok()?;
    Some(PastePayload::Image { mime: "image/png", bytes: encoded.into_inner() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_clipboard_prefers_files_then_original_png_and_only_explicit_text_for_search() {
        use gpui::{ClipboardEntry as Entry, ClipboardItem, ExternalPaths, Image, ImageFormat};
        let mut item = ClipboardItem::new_string("caption".into());
        item.entries.push(String::from("caption").into());
        item.entries.push(Image::from_bytes(ImageFormat::Jpeg, vec![1]).into());
        item.entries.push(Image::from_bytes(ImageFormat::Png, vec![2, 3]).into());
        let paths = vec![PathBuf::from("file.png")];
        item.entries.push(Entry::ExternalPaths(ExternalPaths(paths.clone().into())));
        assert!(matches!(desktop_entry(item.clone(), false), Some(Entry::String(s)) if s.text == "caption"));
        assert!(matches!(desktop_entry(item.clone(), true).and_then(desktop_media),
            Some(PastePayload::Files(p)) if p == paths));
        item.entries.pop();
        assert!(matches!(desktop_entry(item, true).and_then(desktop_media),
            Some(PastePayload::Image { mime: "image/png", bytes }) if bytes == [2, 3]));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn owned_payloads_keep_actual_file_and_image_lengths() {
        let paths = (0..40).map(|i| PathBuf::from(format!("/fixture/{i}.png"))).collect();
        assert!(matches!(media_payload(gpui_linux::ComposerPaste::Files(paths)),
            Some(PastePayload::Files(paths)) if paths.len() == 40));
        let bytes = vec![0; 8 * 1024 * 1024 + 1]; // Owned bytes only; no clipboard or codec access.
        assert!(matches!(media_payload(gpui_linux::ComposerPaste::Image { mime: "image/png", bytes }),
            Some(PastePayload::Image { mime: "image/png", bytes }) if bytes.len() == 8 * 1024 * 1024 + 1));
        assert!(media_payload(gpui_linux::ComposerPaste::Files(vec![])).is_none());
        assert!(media_payload(gpui_linux::ComposerPaste::Image { mime: "image/png", bytes: vec![] }).is_none());
        assert!(media_payload(gpui_linux::ComposerPaste::Image { mime: "text/plain", bytes: vec![1] }).is_none());
    }
}
