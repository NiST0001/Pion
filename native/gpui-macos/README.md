# Pinned GPUI macOS platform source

Oneiron patches Apache-2.0 `gpui-pre-macos` 0.3.10 (Zed `08cbb88a152c3751a43e853425a70e9f631a5918`, upstream crate SHA-256 `7e07a5e5c84f0b2160c194a1c852cc89d1942db66867938ceabcd7f763cb4386`). See `LICENSE-APACHE` and `NOTICE`. The application Cargo root supplies the local macOS and WGPU patches.

- `src/platform.rs` shares a WGPU context and Cosmic Text across windows. AppKit Quit goes through the window close decision. GPUI quit stops the event loop and returns to the Rust host.
- `src/window.rs` mounts an AppKit `NSView` with a `CAMetalLayer`. WGPU owns the device, queue, surface configuration and presentation. Display-link ticks and synchronous AppKit redraws share the GPUI frame callback. The latter use Core Animation transactions. Resizing and backing-scale changes use device pixels.
- `src/window/surface.rs` passes the same view handle to `WgpuRenderer` and the GPUI host. `startup_toplevel` resolves a weak main-thread owner. `shared_gpu` exposes its original device and error state. `park` stops frame delivery and orders the window out without releasing the surface during shutdown.

The local `../gpui-apple` subset supplies the dispatcher, thermal notifications and Keychain. Headless fixtures use WGPU. Interactive windows use the shared WGSL and transcript replay path in `../gpui-wgpu`. Native compilation, Metal presentation, Retina transitions, IME and shutdown require macOS verification.
