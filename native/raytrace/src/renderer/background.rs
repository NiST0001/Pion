//! Wallpaper clock, source bindings and media uploads.
use super::{DotAnimation, DotMatrix, Renderer, device_poll};

impl Renderer {
    pub fn set_scene_time(&mut self, seconds: f64) {
        if !seconds.is_finite() || seconds < self.source_seconds { return; }
        if !self.motion_running() {
            // Track elapsed host time without scheduling an empty backdrop.
            self.source_seconds = seconds;
            return;
        }
        let next = phase_step(self.scene_seconds, seconds-self.source_seconds, self.scene.parameters.motion_speed);
        self.source_seconds = seconds;
        self.scene_seconds = next;
    }
    pub fn motion_running(&self) -> bool {
        self.optics.is_some() && self.scene.parameters.motion_speed > 0.0
            && self.dot_matrix.as_ref().is_some_and(DotMatrix::is_procedural)
    }
    /// Install a top-down, straight-alpha sRGB SVG raster at device-supported dimensions.
    /// Contains the full composition on the existing finite Z=0 backdrop.
    pub fn set_svg_dot_background(&mut self, width: u32, height: u32, rgba: &[u8],
        _animation: DotAnimation) -> Result<(), String> {
        self.install_dot_background(|device, queue| DotMatrix::new_svg(device, queue, width, height, rgba))
    }
    /// Submit only on the window's queue. Offscreen copies never touch the installed wallpaper or its clock.
    pub fn submit_wallpaper_gallery(&self, gallery: crate::dot_matrix::WallpaperGallery)
        -> impl FnOnce() -> Result<Vec<u8>, String> + Send + use<> {
        let device = self.device.clone();
        let loss = self.device_loss.clone();
        gallery.submit(&self.queue, move |submission| {
            let request = wgpu::PollType::Wait { submission_index: Some(submission), timeout: None };
            device_poll::poll_with_loss(&loss, || device.poll(request))
                .map(|_| ()).map_err(|error| format!("wallpaper gallery: {error}"))
        })
    }
    pub fn set_landscape_background(&mut self, scene: crate::landscape::Landscape) -> Result<(), String> {
        self.install_dot_background(|device, queue| Ok(DotMatrix::new_landscape(device, queue, scene)))
    }
    /// Install the asset-free, shader-clock dawn on the existing finite Z=0 backdrop.
    pub fn set_dawn_procedural_background(&mut self, seed: u32) -> Result<(), String> {
        self.install_dot_background(|device, _queue| Ok(DotMatrix::new_dawn_procedural(device, seed)))
    }
    /// Change the installed procedural dawn's seed without rebuilding its GPU resources.
    /// Returns an error for any other background source.
    pub fn set_dawn_procedural_seed(&mut self, seed: u32) -> Result<(), String> {
        self.check_error()?;
        let dots = self.dot_matrix.as_mut().ok_or("procedural Dawn background unavailable")?;
        if dots.set_dawn_procedural_seed(seed)? { self.invalidate_dot_background(); }
        Ok(())
    }
    /// Queue a new straight-alpha sRGB frame for the installed SVG canvas at its original extent.
    /// The host owns rasterization and timing; the next accepted render refreshes the optics.
    pub fn update_svg_background(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
        self.check_error()?;
        let dots = self.dot_matrix.as_ref().ok_or("SVG background unavailable")?;
        dots.update_svg(&self.queue, width, height, rgba)?;
        self.invalidate_dot_background();
        self.check_error()
    }
    fn install_dot_background(&mut self,
        create: impl FnOnce(&wgpu::Device, &wgpu::Queue) -> Result<DotMatrix, String>) -> Result<(), String> {
        self.check_error()?;
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let created = create(&self.device, &self.queue).map(|dots| {
            let groups = self.optics.as_ref().map(|optics| optics.background_bindings(&self.device, None));
            (dots, groups)
        });
        let validation = pollster::block_on(scope.pop());
        let (dots, groups) = created?;
        if let Some(error) = validation { return Err(format!("wallpaper validation: {error}")); }
        self.check_error()?;
        self.dot_matrix = Some(dots);
        self.image_background = None;
        self.media_revision = None;
        if let (Some(optics), Some((source, lens))) = (&mut self.optics, groups) {
            optics.frame.frost.source = source;
            optics.frame.lens_optics = lens;
        }
        self.invalidate_dot_background();
        Ok(())
    }
    fn invalidate_dot_background(&mut self) {
        if let Some(optics) = &mut self.optics {
            optics.frame.background_valid = false;
            optics.frame.frost_valid = false;
            optics.frame.lens_valid = false;
        }
    }
    /// One explicit local image per instance.
    pub fn set_image_background(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
        if self.image_background.is_some() { return Err("image background already configured".into()); }
        self.install_media_background(0, 0, width, height, rgba)
    }

    fn install_media_background(&mut self, source: u64, sequence: u64, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
        self.check_error()?;
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let created = crate::image_background::ImageBackground::new(&self.device, &self.queue, width, height, rgba)
            .map(|image| {
                let groups = self.optics.as_ref().map(|optics| optics.background_bindings(&self.device, Some(image.view())));
                (image, groups)
            });
        if let Some(error) = pollster::block_on(scope.pop()) { return Err(format!("image background validation: {error}")); }
        let (image, groups) = created?;
        self.check_error()?;
        if let (Some(optics), Some((source, lens))) = (&mut self.optics, groups) {
            optics.frame.frost.source = source;
            optics.frame.lens_optics = lens;
            optics.frame.frost_valid = false;
            optics.frame.lens_valid = false;
        }
        self.image_background = Some(image);
        self.dot_matrix = None;
        self.media_revision = Some((source, sequence));
        let mode = if self.optics.is_some() { "finite cover plane" } else { "hidden in forced colors" };
        eprintln!("[oneiron-raytrace] media source={source} frame={sequence} {width}x{height}; {mode}");
        Ok(())
    }

    /// Upload a newer frame from the instance's fixed media source. Source zero is reserved for still images.
    pub fn update_media_background(&mut self, source: u64, sequence: u64, width: u32, height: u32, rgba: &[u8]) -> Result<bool, String> {
        if !accept_media_revision(self.media_revision, source, sequence)? { return Ok(false); }
        if self.media_revision.is_none() {
            self.install_media_background(source, sequence, width, height, rgba)?;
            return Ok(true);
        }
        self.check_error()?;
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let updated = self.image_background.as_ref().expect("media revision has texture").update(&self.queue, width, height, rgba);
        let validation = pollster::block_on(scope.pop());
        updated?;
        // The existing media texture may already have been written.
        if let Some(optics) = &mut self.optics {
            optics.frame.frost_valid = false;
            optics.frame.lens_valid = false;
        }
        if let Some(error) = validation { return Err(format!("media frame validation: {error}")); }
        self.check_error()?;
        self.media_revision = Some((source, sequence));
        Ok(true)
    }
}

pub(super) fn phase_step(phase: f64, delta: f64, speed: f32) -> f64 {
    phase + delta.max(0.0)*f64::from(speed)
}

pub(super) fn accept_media_revision(current: Option<(u64, u64)>, source: u64, sequence: u64) -> Result<bool, String> {
    if source == 0 { return Err("media source zero is reserved for still images".into()); }
    match current {
        Some((owner, _)) if owner != source => Err("media frame belongs to another source".into()),
        Some((_, last)) => Ok(sequence > last),
        None => Ok(true),
    }
}
