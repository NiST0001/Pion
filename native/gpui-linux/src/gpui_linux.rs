#![cfg(any(target_os = "linux", target_os = "freebsd"))]
mod linux;

pub use linux::{current_platform, linux_platform};
#[cfg(feature = "wayland")]
pub use linux::{ComposerPaste, ComposerPasteTask, StartupToplevel, is_composer_paste_key, request_composer_paste, request_terminal_paste, startup_toplevel};
