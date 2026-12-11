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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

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
