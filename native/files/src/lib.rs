//! Filesystem model shared by the chooser and independent desktop hosts.
pub mod completion;
pub mod directory;
pub mod places;
#[cfg(windows)] mod windows;
#[cfg_attr(windows, path = "watch/windows.rs")]
#[cfg_attr(target_os = "macos", path = "watch/macos.rs")]
pub mod watch;
pub mod transfer;
pub mod desktop;
pub mod preview;
pub mod session;

// Both macOS and Windows ship libarchive's bsdtar under the name tar.
const BSDTAR: &str = if cfg!(any(windows, target_os = "macos")) { "tar" } else { "bsdtar" };
#[cfg(test)] mod tests;
