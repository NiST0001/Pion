//! AppKit owns the NSView and its backing layer; WGPU owns the drawable and present.
use super::{MacWindow, MacWindowState, should_close};
use dispatch2::MainThreadBound;
use gpui::Scene;
use gpui_wgpu::{DeviceErrorState, GpuContext, WgpuRenderer, WgpuSurfaceConfig, wgpu};
use objc2::{MainThreadMarker, Message, msg_send, rc::Retained, runtime::AnyObject};
use parking_lot::Mutex;
use raw_window_handle as rwh;
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, Weak},
};

// The instance retains a clone as its display source. AppKit's display handle
// carries no pointers; only surface creation on the main thread needs the view.
#[derive(Clone, Debug)]
struct SurfaceView(Arc<MainThreadBound<rwh::AppKitWindowHandle>>);

impl SurfaceView {
    fn new(handle: rwh::AppKitWindowHandle, marker: MainThreadMarker) -> Self {
        Self(Arc::new(MainThreadBound::new(handle, marker)))
    }
}

impl rwh::HasDisplayHandle for SurfaceView {
    fn display_handle(&self) -> Result<rwh::DisplayHandle<'_>, rwh::HandleError> {
        Ok(rwh::DisplayHandle::appkit())
    }
}

impl rwh::HasWindowHandle for SurfaceView {
    fn window_handle(&self) -> Result<rwh::WindowHandle<'_>, rwh::HandleError> {
        let marker = crate::main_thread_marker().ok_or(rwh::HandleError::Unavailable)?;
        // SAFETY: MacWindow mounts this view before creating the surface and
        // drops the renderer before releasing the native window and its views.
        Ok(unsafe { rwh::WindowHandle::borrow_raw((*self.0.get(marker)).into()) })
    }
}

thread_local! {
    static WINDOWS: RefCell<HashMap<rwh::AppKitWindowHandle, Weak<Mutex<MacWindowState>>>> =
        RefCell::new(HashMap::new());
}

/// Main-thread access to the original surface without retaining its owner.
#[derive(Clone)]
pub struct StartupToplevel {
    state: Weak<Mutex<MacWindowState>>,
    _main_thread: MainThreadMarker,
}

pub fn startup_toplevel(window: &impl rwh::HasWindowHandle) -> Option<StartupToplevel> {
    let rwh::RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
        return None;
    };
    Some(StartupToplevel {
        state: WINDOWS.with(|windows| windows.borrow().get(&handle).cloned())?,
        _main_thread: crate::main_thread_marker()?,
    })
}

impl StartupToplevel {
    pub fn shared_gpu(&self) -> Option<(wgpu::Device, Arc<DeviceErrorState>)> {
        self.state.upgrade()?.lock().renderer.as_ref()?.shared_gpu()
    }

    /// Stop the display link and hide the window while the original GPU drains.
    pub fn park(&self) -> bool {
        let Some(owner) = self.state.upgrade() else {
            return false;
        };
        let mut state = owner.lock();
        if state.parked || state.renderer.is_none() {
            return false;
        }
        state.parked = true;
        state.stop_display_link();
        let window = state.native_window().retain();
        drop(state);
        // `orderOut:` can deliver activation and occlusion callbacks synchronously.
        window.orderOut(None);
        true
    }
}

impl MacWindow {
    pub(super) fn mount_surface(&self, gpu_context: GpuContext) -> anyhow::Result<()> {
        let (handle, size) = {
            let state = self.0.lock();
            let scale = state.update_layer_scale();
            (
                state.appkit_handle(),
                state.content_size().to_device_pixels(scale),
            )
        };
        // raw-window-metal asks the view for its layer here. The view's ivar
        // and superview must already be installed, and AppKit may call us back.
        let renderer = WgpuRenderer::new(
            gpu_context,
            &SurfaceView::new(handle, self.1),
            WgpuSurfaceConfig {
                size,
                transparent: false,
                preferred_present_mode: None,
            },
            None,
        )?;
        self.0.lock().renderer = Some(renderer);
        WINDOWS.with(|windows| windows.borrow_mut().insert(handle, Arc::downgrade(&self.0)));
        Ok(())
    }

    pub(crate) fn should_quit() -> bool {
        let owners: Vec<_> = WINDOWS.with(|windows| {
            windows
                .borrow()
                .values()
                .filter_map(Weak::upgrade)
                .collect()
        });
        owners.iter().all(should_close)
    }
}

impl MacWindowState {
    pub(super) fn appkit_handle(&self) -> rwh::AppKitWindowHandle {
        rwh::AppKitWindowHandle::new(self.native_view.cast())
    }

    fn backing_layer(&self) -> Option<Retained<AnyObject>> {
        // SAFETY: GPUIView's makeBackingLayer returns a CAMetalLayer. AppKit
        // may notify us of scale changes before mounting its backing layer.
        unsafe { msg_send![self.native_view.as_ptr(), layer] }
    }

    pub(super) fn update_layer_scale(&self) -> f32 {
        let scale = self.scale_factor();
        if let Some(layer) = self.backing_layer() {
            unsafe {
                let _: () = msg_send![&*layer, setContentsScale: scale as f64];
            }
        }
        scale
    }

    pub(super) fn present_with_transaction(&self, enabled: bool) {
        // WGPU Metal reads this flag when it acquires the drawable.
        if let Some(layer) = self.backing_layer() {
            unsafe {
                let _: () = msg_send![&*layer, setPresentsWithTransaction: enabled];
            }
        }
    }

    pub(super) fn unmount_surface(&mut self) {
        let _ = WINDOWS.try_with(|windows| windows.borrow_mut().remove(&self.appkit_handle()));
        self.renderer.take();
    }

    pub(super) fn frames_enabled(&self) -> bool {
        !self.parked
            && self
                .renderer
                .as_ref()
                .is_some_and(|renderer| !renderer.shared_gpu_failed())
    }

    pub(super) fn draw_frame(&mut self, scene: &Scene, marker: MainThreadMarker) {
        if !self.frames_enabled() {
            return;
        }
        let handle = self.appkit_handle();
        let renderer = self.renderer.as_mut().unwrap();
        if renderer.device_lost() {
            // Only unregistered windows recover. A shared device stays with its
            // underlay owner until the host has its shutdown receipt.
            if let Err(error) = renderer.recover(&SurfaceView::new(handle, marker)) {
                log::warn!("GPU recovery failed, will retry on next frame: {error}");
            }
            self.redraw_requested = true;
            return;
        }
        self.present_pending = !renderer.draw(scene);
        self.redraw_requested = renderer.needs_redraw();
    }
}
