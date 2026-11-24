//! Pion modification: asynchronous selection reads for Composer Ctrl+V.
use super::*;
use gpui::KeyDownEvent;
use std::{cell::RefCell, future::Future, os::fd::AsFd, path::PathBuf, pin::Pin, rc::Weak, time::Instant};
use wayland_client::Proxy;

const COPIED_FILES: &str = "x-special/gnome-copied-files";
const MATE_COPIED_FILES: &str = "x-special/mate-copied-files";
const FILE_BYTES: usize = 128 * 1024;
const IMAGE_BYTES: usize = 8 * 1024 * 1024;
const TEXT_BYTES: usize = 1024 * 1024;
const FILE_COUNT: usize = 32;

pub enum ComposerPaste {
    Files(Vec<PathBuf>),
    Image { mime: &'static str, bytes: Vec<u8> },
    Text(String),
}

pub type ComposerPasteTask = Pin<Box<dyn Future<Output = Option<ComposerPaste>>>>;
type ReadOffer = Box<dyn FnOnce(bool) -> ComposerPasteTask>;
// Outer Option marks Ctrl+V; inner Option is its one-shot read capability.
thread_local! { static CTRL_V: RefCell<Option<Option<ReadOffer>>> = const { RefCell::new(None) }; }

/// True only during dispatch of the originating Wayland Ctrl+V key, including repeats.
pub fn is_composer_paste_key() -> bool {
    CTRL_V.with(|slot| slot.borrow().is_some())
}

/// Claim the current press at most once. A held key has no read capability.
pub fn request_composer_paste(rich: bool) -> Option<ComposerPasteTask> {
    let read = CTRL_V.with(|slot| slot.borrow_mut().as_mut()?.take())?;
    Some(read(rich))
}

pub(in crate::linux::wayland) fn dispatch_clipboard_key(
    event: &KeyDownEvent,
    read: impl FnOnce(bool) -> ComposerPasteTask + 'static,
    dispatch: impl FnOnce(),
) {
    let mods = event.keystroke.modifiers;
    let ctrl_v = event.keystroke.key == "v" && mods.control
        && !mods.alt && !mods.shift && !mods.platform && !mods.function;
    let previous = CTRL_V.replace(ctrl_v.then(|| (!event.is_held).then(|| Box::new(read) as ReadOffer)));
    struct Restore(Option<Option<ReadOffer>>);
    impl Drop for Restore {
        fn drop(&mut self) { CTRL_V.replace(self.0.take()); }
    }
    let _restore = Restore(previous);
    dispatch();
}

impl Clipboard {
    pub(in crate::linux::wayland) fn request_composer_paste(&self, rich: bool) -> ComposerPasteTask {
        let offer = self.current_offer.clone();
        let local_text = offer.as_ref().filter(|offer| offer.has_mime_type(&self.self_mime))
            .map(|_| self.contents.as_ref().and_then(|item| item.text()));
        let epoch = Rc::downgrade(&self.composer_offer_epoch);
        let deadline = Instant::now() + PIPE_READ_TIMEOUT;
        Box::pin(async move {
            let offer = offer?;
            if Instant::now() >= deadline || epoch.strong_count() == 0 || !offer.inner.is_alive() {
                return None;
            }
            if let Some(text) = local_text {
                return bounded_text(text?);
            }
            let receive = |mime: &'static str, limit| read_bounded(&offer, &epoch, mime, limit, deadline);
            if rich {
                if let Some(mime) = [COPIED_FILES, MATE_COPIED_FILES, FILE_LIST_MIME_TYPE]
                    .into_iter().find(|mime| offer.has_mime_type(mime))
                    && let Some(bytes) = receive(mime, FILE_BYTES).await
                    && let Some(paths) = local_file_list(&bytes, mime != FILE_LIST_MIME_TYPE)
                {
                    return Some(ComposerPaste::Files(paths));
                }
                if let Some(mime) = ["image/png", "image/jpeg"].into_iter().find(|mime| offer.has_mime_type(mime))
                    && let Some(bytes) = receive(mime, IMAGE_BYTES).await.filter(|bytes| !bytes.is_empty())
                {
                    return Some(ComposerPaste::Image { mime, bytes });
                }
            }
            // One plain-text negotiation on the same offer, with no stock reread.
            let mime = TEXT_MIME_TYPES.into_iter().find(|mime| offer.has_mime_type(mime))?;
            bounded_text(String::from_utf8(receive(mime, TEXT_BYTES).await?).ok()?)
        })
    }
}

fn bounded_text(text: String) -> Option<ComposerPaste> {
    (!text.is_empty() && text.len() <= TEXT_BYTES && !text.contains('\0'))
        .then(|| ComposerPaste::Text(text.replace("\r\n", "\n")))
}

async fn read_bounded(offer: &DataOffer<WlDataOffer>, epoch: &Weak<()>, mime: &str, limit: usize, deadline: Instant) -> Option<Vec<u8>> {
    if Instant::now() >= deadline || epoch.strong_count() == 0 || !offer.inner.is_alive() { return None; }
    let (read, write) = std::io::pipe().ok()?;
    let read = smol::Async::new(File::from(OwnedFd::from(read))).ok()?;
    offer.inner.receive_data(mime.into(), write.as_fd());
    drop(write);
    // Yield on readiness so WaylandSource can flush the receive and dispatch
    // the sender. A timeout bounds transfer lifetime, not event-loop latency.
    smol::future::race(async {
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            let n = read.read_with(|mut file| file.read(&mut chunk)).await.ok()?;
            if Instant::now() >= deadline || epoch.strong_count() == 0 || !offer.inner.is_alive() { return None; }
            if n == 0 { return Some(buffer); }
            if n > limit - buffer.len() { return None; }
            buffer.extend_from_slice(&chunk[..n]);
            if buffer.len() % (128 * 1024) < n { smol::future::yield_now().await; }
        }
    }, async {
        smol::Timer::at(deadline).await;
        None
    }).await
}

fn local_file_list(bytes: &[u8], copied_files: bool) -> Option<Vec<PathBuf>> {
    let mut lines = std::str::from_utf8(bytes).ok()?.lines();
    // A file-manager cut can be copied into this draft without mutating the source.
    if copied_files && !matches!(lines.next(), Some("copy" | "cut")) { return None; }
    let mut paths = Vec::new();
    for line in lines {
        if line.is_empty() || (!copied_files && line.starts_with('#')) { continue; }
        if paths.len() == FILE_COUNT { return None; }
        paths.push(local_file_uri(line)?);
    }
    (!paths.is_empty()).then_some(paths)
}

fn local_file_uri(uri: &str) -> Option<PathBuf> {
    // Parse literally: reject alternate authorities and dot segments before any
    // path is passed to the workspace/host for independent admission.
    if uri.len() > 3 * 4096 + 16 { return None; }
    let raw = uri.strip_prefix("file://")?;
    let (host, encoded) = raw.split_once('/')?;
    if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") { return None; }
    let mut path = vec![b'/'];
    let mut octets = encoded.bytes();
    while let Some(byte) = octets.next() {
        let decoded = match byte {
            b'%' => {
                let hi = char::from(octets.next()?).to_digit(16)? as u8;
                let lo = char::from(octets.next()?).to_digit(16)? as u8;
                let value = hi * 16 + lo;
                if value == b'/' { return None; }
                value
            }
            b'?' | b'#' | b' ' => return None,
            _ => byte,
        };
        if decoded < 0x20 || decoded == 0x7f || decoded == b'\\' || path.len() == 4096 { return None; }
        path.push(decoded);
    }
    let path = String::from_utf8(path).ok()?;
    if path[1..].split('/').any(|part| part.is_empty() || part == "." || part == "..")
        || path.chars().any(|ch| ch.is_control() || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    { return None; }
    Some(PathBuf::from(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unmodified_ctrl_v_claims_one_read_per_press() {
        let mut event = KeyDownEvent {
            keystroke: gpui::Keystroke::parse("ctrl-v").unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        let read = |_| -> ComposerPasteTask { Box::pin(async { None }) };
        assert!(!is_composer_paste_key());
        assert!(request_composer_paste(true).is_none());
        dispatch_clipboard_key(&event, read, || {
            assert!(is_composer_paste_key());
            assert!(request_composer_paste(true).is_some());
            assert!(request_composer_paste(true).is_none());
        });
        event.is_held = true;
        dispatch_clipboard_key(&event, read, || {
            assert!(is_composer_paste_key());
            assert!(request_composer_paste(true).is_none());
        });
        event.is_held = false;
        event.keystroke.modifiers.shift = true;
        dispatch_clipboard_key(&event, read, || assert!(!is_composer_paste_key()));
        assert!(!is_composer_paste_key());
    }

    #[test]
    fn bounded_file_mimes_decode_only_local_uris() {
        let files = local_file_list(b"copy\r\nfile:///proj/a%20b.png\r\nfile://localhost/proj/%23.md\r\n", true).unwrap();
        assert_eq!(files.as_slice(), &[PathBuf::from("/proj/a b.png"), PathBuf::from("/proj/#.md")]);
        assert!(local_file_list(b"# comment\nfile:///proj/a.md\n", false).is_some());
        for uri in ["/proj/a.md", "https://example.org/a", "file://peer/proj/a", "file:////proj/a", "file:///proj/%2e%2e/a", "file:///proj/a%2Fb", "file:///proj/a%00", "file:///proj/a?query", "file:///proj/%", "file:///proj/%FF", "file:///proj/%5Cfoo", "file:///proj/%E2%80%AEfoo"] {
            assert!(local_file_uri(uri).is_none(), "{uri}");
        }
        assert!(local_file_list(b"file:///proj/a\nhttps://example.org/a\n", false).is_none());
        assert!(local_file_list(b"file:///proj/a\n".repeat(FILE_COUNT + 1).as_slice(), false).is_none());
    }
}
