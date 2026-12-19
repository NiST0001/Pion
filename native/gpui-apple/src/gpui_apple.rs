#![cfg(any(target_os = "macos", target_os = "ios"))]
//! Oneiron uses GPUI's dispatcher and system services; WGPU owns Metal rendering.
mod dispatcher;
pub mod keychain;
pub mod thermal;

use objc2::MainThreadMarker;

pub use dispatcher::{AppleActivity, AppleDispatcher};

#[inline]
pub fn main_thread_marker() -> Option<MainThreadMarker> {
    thread_local! {
        static MAIN_THREAD_MARKER: Option<MainThreadMarker> = MainThreadMarker::new();
    }
    MAIN_THREAD_MARKER.with(|marker| *marker)
}

#[cfg(test)]
mod tests {
    use super::main_thread_marker;

    #[test]
    fn main_thread_marker_rejects_background_threads() {
        std::thread::spawn(|| {
            assert_eq!(main_thread_marker(), None);
            assert_eq!(main_thread_marker(), None);
        })
        .join()
        .expect("background thread panicked");
    }
}
