#![cfg(any(target_os = "linux", target_os = "freebsd"))]
mod linux;

thread_local! {
    static KEYMAP: std::cell::Cell<Option<fn(&mut gpui::Keystroke)>> = const { std::cell::Cell::new(None) };
}

/// Translate before GPUI key binding resolution and clipboard offer dispatch.
pub fn set_keymap(map: fn(&mut gpui::Keystroke)) {
    KEYMAP.set(Some(map));
}

fn mapped_key(mut key: gpui::Keystroke) -> gpui::Keystroke {
    if let Some(map) = KEYMAP.get() { map(&mut key); }
    key
}

pub use linux::{current_platform, linux_platform};
#[cfg(feature = "wayland")]
pub use linux::{ComposerPaste, ComposerPasteTask, StartupToplevel, is_composer_paste_key, request_composer_paste, request_terminal_paste, startup_toplevel};
