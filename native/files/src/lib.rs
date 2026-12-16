//! Filesystem model shared by the chooser and independent desktop hosts.
pub mod completion;
pub mod directory;
pub mod places;
pub mod watch;
pub mod transfer;
pub mod desktop;
pub mod preview;
pub mod session;
#[cfg(test)] mod tests;
