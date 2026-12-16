//! Pion modification: asynchronous selection reads for Composer and terminal.
use super::*;
use gpui::KeyDownEvent;
use std::{cell::RefCell, future::Future, os::fd::AsFd, path::PathBuf, pin::Pin};
use wayland_client::Proxy;

pub(in crate::linux::wayland) const COPIED_FILES: &str = "x-special/gnome-copied-files";
const MATE_COPIED_FILES: &str = "x-special/mate-copied-files";

pub enum ComposerPaste {
    Files(Vec<PathBuf>),
    Image { mime: &'static str, bytes: Vec<u8> },
    Text(String),
}

pub type ComposerPasteTask = Pin<Box<dyn Future<Output = Option<ComposerPaste>>>>;
type ReadOffer = Box<dyn FnOnce(bool) -> ComposerPasteTask>;
struct PastePress {
    shift: bool,
    read: Option<ReadOffer>,
}
thread_local! { static CTRL_V: RefCell<Option<PastePress>> = const { RefCell::new(None) }; }

/// True only during dispatch of the originating Wayland Ctrl+V key, including repeats.
pub fn is_composer_paste_key() -> bool {
    CTRL_V.with(|slot| slot.borrow().as_ref().is_some_and(|press| !press.shift))
}

/// Claim the current press at most once. A held key has no read capability.
fn take_read(shift: bool) -> Option<ReadOffer> {
    CTRL_V.with(|slot| slot.borrow_mut().as_mut().filter(|press| press.shift == shift)?.read.take())
}

pub fn request_composer_paste(rich: bool) -> Option<ComposerPasteTask> {
    take_read(false).map(|read| read(rich))
}

/// Ctrl+Shift+V in the terminal shares the reader, requesting only plain text.
pub fn request_terminal_paste() -> Option<ComposerPasteTask> {
    take_read(true).map(|read| read(false))
}

pub(in crate::linux::wayland) fn dispatch_clipboard_key(
    event: &KeyDownEvent,
    read: impl FnOnce(bool) -> ComposerPasteTask + 'static,
    dispatch: impl FnOnce(),
) {
    let mods = event.keystroke.modifiers;
    let ctrl_v = event.keystroke.key == "v" && mods.control
        && !mods.alt && !mods.platform && !mods.function;
    let previous = CTRL_V.replace(ctrl_v.then(|| PastePress {
        shift: mods.shift, read: (!event.is_held).then(|| Box::new(read) as ReadOffer),
    }));
    struct Restore(Option<PastePress>);
    impl Drop for Restore {
        fn drop(&mut self) { CTRL_V.replace(self.0.take()); }
    }
    let _restore = Restore(previous);
    dispatch();
}

impl Clipboard {
    // Picker menu and keyboard paste share the offer and its retirement signal.
    pub(in crate::linux::wayland) fn read_file_offer(&self) -> Option<impl Future<Output = Option<ClipboardItem>> + use<>> {
        let offer = self.current_offer.clone()?;
        if offer.has_mime_type(&self.self_mime) { return None; }
        let mime = [COPIED_FILES, MATE_COPIED_FILES, FILE_LIST_MIME_TYPE].into_iter().find(|m| offer.has_mime_type(m))?;
        let retired = self.composer_offer_epoch.1.clone();
        Some(async move {
            let bytes = read_offer(&offer, &retired, mime).await?;
            let paths = local_file_list(&bytes, mime != FILE_LIST_MIME_TYPE)?;
            let mut item = ClipboardItem::new_string_with_metadata(String::new(),
                if mime != FILE_LIST_MIME_TYPE && bytes.starts_with(b"cut\n") { "cut" } else { "copy" }.into());
            item.entries.push(ClipboardEntry::ExternalPaths(gpui::ExternalPaths(paths.into_iter().collect())));
            Some(item)
        })
    }

    pub(in crate::linux::wayland) fn request_composer_paste(&self, rich: bool) -> ComposerPasteTask {
        let offer = self.current_offer.clone();
        let local_text = offer.as_ref().filter(|offer| offer.has_mime_type(&self.self_mime))
            .map(|_| self.contents.as_ref().and_then(|item| item.text()));
        let retired = self.composer_offer_epoch.1.clone();
        Box::pin(async move {
            let offer = offer?;
            if retired.is_closed() || !offer.inner.is_alive() {
                return None;
            }
            if let Some(text) = local_text {
                return plain_text(text?);
            }
            let receive = |mime: &'static str| read_offer(&offer, &retired, mime);
            if rich {
                if let Some(mime) = [COPIED_FILES, MATE_COPIED_FILES, FILE_LIST_MIME_TYPE]
                    .into_iter().find(|mime| offer.has_mime_type(mime))
                    && let Some(bytes) = receive(mime).await
                    && let Some(paths) = local_file_list(&bytes, mime != FILE_LIST_MIME_TYPE)
                {
                    return Some(ComposerPaste::Files(paths));
                }
                if let Some(mime) = ["image/png", "image/jpeg"].into_iter().find(|mime| offer.has_mime_type(mime))
                    && let Some(bytes) = receive(mime).await.filter(|bytes| !bytes.is_empty())
                {
                    return Some(ComposerPaste::Image { mime, bytes });
                }
            }
            // One plain-text negotiation on the same offer, with no stock reread.
            let mime = TEXT_MIME_TYPES.into_iter().find(|mime| offer.has_mime_type(mime))?;
            plain_text(String::from_utf8(receive(mime).await?).ok()?)
        })
    }
}

fn plain_text(text: String) -> Option<ComposerPaste> {
    (!text.is_empty() && !text.contains('\0'))
        .then(|| ComposerPaste::Text(text.replace("\r\n", "\n")))
}

async fn read_offer(offer: &DataOffer<WlDataOffer>, retired: &smol::channel::Receiver<()>, mime: &str) -> Option<Vec<u8>> {
    if retired.is_closed() || !offer.inner.is_alive() { return None; }
    let (read, write) = std::io::pipe().ok()?;
    let read = smol::Async::new(File::from(OwnedFd::from(read))).ok()?;
    offer.inner.receive_data(mime.into(), write.as_fd());
    drop(write);
    read_pipe(read, retired, || offer.inner.is_alive()).await
}

async fn read_pipe(
    read: smol::Async<File>,
    retired: &smol::channel::Receiver<()>,
    alive: impl Fn() -> bool,
) -> Option<Vec<u8>> {
    // Yield on readiness so WaylandSource can flush the receive and dispatch
    // the sender. Selection replacement or keyboard leave retires the read.
    smol::future::race(async {
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            let n = read.read_with(|mut file| file.read(&mut chunk)).await.ok()?;
            if retired.is_closed() || !alive() { return None; }
            if n == 0 { return Some(buffer); }
            buffer.extend_from_slice(&chunk[..n]);
            if buffer.len() % (128 * 1024) < n { smol::future::yield_now().await; }
        }
    }, async {
        let _ = retired.recv().await;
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
        paths.push(local_file_uri(line)?);
    }
    (!paths.is_empty()).then_some(paths)
}

fn local_file_uri(uri: &str) -> Option<PathBuf> {
    // Parse literally: reject alternate authorities and dot segments before any
    // path is passed to the workspace/host for independent admission.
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
        if decoded < 0x20 || decoded == 0x7f || decoded == b'\\' { return None; }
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
    fn composer_and_terminal_claim_only_their_own_paste_press() {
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
            assert!(request_terminal_paste().is_none());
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
        dispatch_clipboard_key(&event, move |rich| { assert!(!rich); read(rich) }, || {
            assert!(!is_composer_paste_key());
            assert!(request_composer_paste(true).is_none());
            assert!(request_terminal_paste().is_some());
            assert!(request_terminal_paste().is_none());
        });
        event.is_held = true;
        dispatch_clipboard_key(&event, read, || assert!(request_terminal_paste().is_none()));
        assert!(!is_composer_paste_key());
    }

    #[test]
    fn retiring_an_offer_wakes_stalled_readers_and_leaves_the_next_offer_live() {
        use std::io::Write;
        let pipe = || {
            let (read, write) = std::io::pipe().unwrap();
            (smol::Async::new(File::from(OwnedFd::from(read))).unwrap(), write)
        };
        smol::block_on(async {
            let (owner, retired) = smol::channel::bounded(1);
            let (read, mut stalled) = pipe();
            stalled.write_all(b"partial").unwrap();
            let mut pending = std::pin::pin!(read_pipe(read, &retired, || true));
            assert_eq!(smol::future::poll_once(&mut pending).await, None);
            drop(owner);
            assert_eq!(smol::future::poll_once(&mut pending).await, Some(None));
            drop(stalled);

            let (_next_owner, next) = smol::channel::bounded(1);
            let (read, mut write) = pipe();
            write.write_all(b"complete").unwrap();
            drop(write);
            assert_eq!(read_pipe(read, &next, || true).await.unwrap(), b"complete");
        });
    }

    #[test]
    fn file_mimes_decode_only_local_uris() {
        let files = local_file_list(b"copy\r\nfile:///proj/a%20b.png\r\nfile://localhost/proj/%23.md\r\n", true).unwrap();
        assert_eq!(files.as_slice(), &[PathBuf::from("/proj/a b.png"), PathBuf::from("/proj/#.md")]);
        assert!(local_file_list(b"# comment\nfile:///proj/a.md\n", false).is_some());
        for uri in ["/proj/a.md", "https://example.org/a", "file://peer/proj/a", "file:////proj/a", "file:///proj/%2e%2e/a", "file:///proj/a%2Fb", "file:///proj/a%00", "file:///proj/a?query", "file:///proj/%", "file:///proj/%FF", "file:///proj/%5Cfoo", "file:///proj/%E2%80%AEfoo"] {
            assert!(local_file_uri(uri).is_none(), "{uri}");
        }
        assert!(local_file_list(b"file:///proj/a\nhttps://example.org/a\n", false).is_none());
        assert_eq!(local_file_list(&b"file:///proj/a\n".repeat(40), false).unwrap().len(), 40);
        assert!(local_file_uri(&format!("file:///{}a", "path/".repeat(1024))).is_some());
        assert!(matches!(plain_text("界".repeat(400_000)), Some(ComposerPaste::Text(text)) if text.len() == 1_200_000));
    }
}
