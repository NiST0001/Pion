//! Rich clipboard payloads for the focused composer. Validation and import
//! happen in the existing private attachment lane.
use std::path::PathBuf;

pub(crate) enum PastePayload {
    Files(Vec<PathBuf>),
    Image { mime: &'static str, bytes: Vec<u8> },
}

#[cfg(target_os = "linux")]
pub(super) fn media_payload(paste: gpui_linux::ComposerPaste) -> Option<PastePayload> {
    const IMAGE_BYTES: usize = 8 * 1024 * 1024;
    match paste {
        gpui_linux::ComposerPaste::Files(paths)
            if (1..=crate::draft_media::MAX_ITEMS).contains(&paths.len()) => Some(PastePayload::Files(paths)),
        gpui_linux::ComposerPaste::Image { mime: mime @ ("image/png" | "image/jpeg"), bytes }
            if (1..=IMAGE_BYTES).contains(&bytes.len()) => Some(PastePayload::Image { mime, bytes }),
        _ => None,
    }
}
