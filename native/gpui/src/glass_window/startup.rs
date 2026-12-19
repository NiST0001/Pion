//! Build the first complete frame on the window thread; observe faults on its original device.
use super::{Control, GraphicsState, Renderer, frame_clock::install_wallpaper, ms, shutdown};
use gpui::AsyncApp;
use gpui_wgpu::UnderlayFrame;
use std::{cell::RefCell, rc::Weak, sync::Arc, time::Instant};

/// Invoked only after the complete frame's Queue::present returns. No App
/// update here: the platform and WGPU are still inside draw.
pub(super) fn after_material_present(owner: Weak<RefCell<GraphicsState>>, app: AsyncApp, size: (u32, u32)) {
    let Some(state) = owner.upgrade() else { return; };
    let (failed, probe) = {
        let mut state = state.borrow_mut();
        if state.closing || state.finished || state.reported_frame { return; }
        if let Some(error) = state.observe_startup_error() { state.fail(error); }
        if state.error.is_some() {
            (true, None)
        } else {
            state.reported_frame = true;
            let kind = if state.preferences.forced_colors { "high-contrast GPUI" } else { "shared glass/GPUI" };
            eprintln!("[oneiron-native] {kind} frame submitted at {}x{}", size.0, size.1);
            if let Some(start) = state.startup_probe {
                eprintln!("[oneiron-startup] stage=first_material_present_return elapsed_ms={:.3} size={}x{} present_feedback=none",
                    ms(start.elapsed()), size.0, size.1);
            }
            (false, state.startup_probe)
        }
    };
    if failed || probe.is_some() {
        if let Some(start) = probe {
            eprintln!("[oneiron-startup] stage=normal_quit_requested elapsed_ms={:.3}", ms(start.elapsed()));
        }
        shutdown::request(&state, &app);
    }
}

impl GraphicsState {
    pub(super) fn observe_startup_error(&mut self) -> Option<String> {
        if let Some(error) = self.registration_error.as_ref().and_then(|error| error.borrow().clone()) {
            return Some(error);
        }
        let errors = self.gpu_errors.as_ref()?;
        if let Some(error) = errors.completion_error() { return Some(error); }
        errors.observe_error(&mut self.error_generation)
    }

    /// Called in the first underlay, after full workspace prepaint and the original-device checks.
    pub(super) fn build_first_underlay(&mut self, frame: &UnderlayFrame<'_>) -> Result<(), String> {
        let settings = self.ui_store.load();
        let image = self.background.take();
        let wallpaper = self.pending_wallpaper.take();
        let build = self.startup_probe.map(|_| Instant::now());
        let context = frame.context;
        let device = context.device.as_ref().clone();
        let queue = context.queue.as_ref().clone();
        let loss = context.errors().loss_state();
        let gpu_frame_profile = context.gpu_frame_profile_requested();
        if gpu_frame_profile {
            if self.preferences.forced_colors {
                eprintln!("[oneiron-gpu-profile] stage=startup status=no_samples reason=forced_colors");
            } else if !device.features().contains(gpui_wgpu::wgpu::Features::TIMESTAMP_QUERY) {
                eprintln!("[oneiron-gpu-profile] stage=startup status=no_samples reason=TIMESTAMP_QUERY_unsupported");
            }
        }
        // A saved Reference/legacy choice must avoid the Post graph's allocation
        // and device floor, while Defaults keeps the original launch preference.
        let render_options = settings.as_ref().and_then(|snapshot|
            self.options.with_saved_render_options(snapshot).ok()).unwrap_or(self.options);
        let renderer = if self.preferences.forced_colors {
            pollster::block_on(Renderer::new_shared_forced_colors(&context.adapter,
                device, queue, frame.size, frame.format, render_options, loss))?
        } else {
            pollster::block_on(Renderer::new_shared_with_loss(&context.adapter,
                device, queue, frame.size, frame.format, render_options, gpu_frame_profile, loss))?
        };
        if let (Some(start), Some(build)) = (self.startup_probe, build) {
            let info = context.adapter.get_info();
            let includes = if self.preferences.forced_colors { "scene,validation" } else { "pipelines,resources,validation" };
            eprintln!("[oneiron-startup] stage=new_shared init_ms={:.3} duration_ms={:.3} includes={includes} backend={:?} device={:?} adapter={:?}",
                ms(build - start), ms(build.elapsed()), info.backend, info.device_type, info.name);
        }

        // Even if a background upload fails, finish still owns this renderer and its queue.
        let renderer = self.renderer.insert(renderer);
        let preferences = settings.map(|snapshot| renderer.restore_startup_settings(&snapshot, self.options).map(|()|
            snapshot.globals.iter().any(|edit| edit.control == Control::Paused && edit.value > 0.5)));
        if !self.preferences.forced_colors {
            if let Some(image) = image { renderer.set_image_background(image.width, image.height, &image.rgba)?; }
            if let Some(wallpaper) = wallpaper { install_wallpaper(renderer, &wallpaper, &self.wallpaper_settings)?; }
        }
        // The first prepaint used startup defaults. Adopt the renderer's restored
        // options before admitting any of its layout-owned lighting inputs.
        self.sync_render_options();
        match preferences {
            Some(Ok(paused)) => { self.paused = paused; self.ui_store_ready = true; }
            Some(Err(error)) => {
                eprintln!("[oneiron-native] UI preferences restore: {error}");
                self.ui_save_error = Some(format!("restore: {error}"));
            }
            None => {}
        }
        Ok(())
    }
}

pub(super) fn watch_gpu(errors: &Arc<gpui_wgpu::DeviceErrorState>, owner: Weak<RefCell<GraphicsState>>,
    app: AsyncApp) -> gpui::Task<()> {
    let errors = Arc::downgrade(errors);
    app.spawn(async move |cx| {
        let Some(error) = gpui_wgpu::DeviceErrorState::wait_for_completion_error(errors).await else { return; };
        let Some(owner) = owner.upgrade() else { return; };
        {
            let mut state = owner.borrow_mut();
            if state.finished { return; }
            let stage = if state.reported_frame { "running" } else { "startup" };
            eprintln!("[oneiron-native] {stage}: {error}");
            state.fail(error);
        }
        shutdown::request(&owner, cx);
    })
}
