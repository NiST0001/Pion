//! Host frame requests and the window, scene, and background playback clocks.
use std::{rc::Rc, sync::Arc, time::Instant};
use gpui::{App, Window};
use pion_raytrace_lab::{dot_matrix::DotAnimation, renderer::Renderer};
use pion_ui::effects::motion::MotionClock;
use crate::dot_background::{PreparedBackground, SvgPlayback, SvgRaster, WallpaperSettings};
use super::{Graphics, GraphicsState, graphics_frame::AcceptedUnderlay, shutdown};

pub(super) struct SvgFrames {
    source: Arc<SvgPlayback>,
    clock: MotionClock,
    was_playing: bool,
    epoch: u64,
    pub(super) uploaded: f64,
    pub(super) reported: bool,
    pub(super) pending: Option<(f64, SvgRaster)>,
}

impl SvgFrames {
    pub(super) fn new(source: Arc<SvgPlayback>) -> Self {
        Self { source, clock: MotionClock::default(), was_playing: false, epoch: 0, uploaded: 0.0, reported: false, pending: None }
    }

    fn advance(&mut self, now: std::time::Duration, playing: bool) -> f64 {
        if self.was_playing && !playing {
            self.epoch = self.epoch.wrapping_add(1);
            self.pending = None;
        }
        self.was_playing = playing;
        let elapsed = self.clock.advance(now, playing);
        self.source.end_seconds().map_or(elapsed, |end| elapsed.min(end))
    }

    fn needs_samples(&self) -> bool {
        self.source.end_seconds().is_none_or(|end| self.uploaded < end)
    }
}

pub(super) fn install_wallpaper(renderer: &mut Renderer, source: &PreparedBackground,
    settings: &WallpaperSettings,
) -> Result<(), String> {
    match source {
        PreparedBackground::DawnProcedural => renderer.set_dawn_procedural_background(settings.dawn_seed),
        // Dawn is the renderer's retained full-color SVG sampling mode, not a preset here.
        PreparedBackground::Svg { raster, .. } =>
            renderer.set_svg_dot_background(raster.width, raster.height, &raster.rgba, DotAnimation::Dawn),
    }
}

impl GraphicsState {
    pub(super) fn apply_wallpaper(&mut self, settings: &WallpaperSettings, source: Option<PreparedBackground>) -> Result<(), String> {
        settings.validate()?;
        self.settle_clock();
        if self.preferences.forced_colors {
            // Keep explicit Apply and its preference write, without installing a hidden GPU background.
            if let Some(video) = &mut self.video { video.finish_blocking()?; }
            self.pending_wallpaper = None;
            self.svg = None;
        } else if let Some(mut source) = source {
            if let Some(video) = &mut self.video { video.finish_blocking()?; }
            if let Some(renderer) = &mut self.renderer {
                install_wallpaper(renderer, &source, settings)?;
                self.pending_wallpaper = None;
                self.svg = source.take_playback().map(SvgFrames::new);
            } else {
                self.svg = source.take_playback().map(SvgFrames::new);
                self.pending_wallpaper = Some(source);
            }
        } else {
            // Only an installed or pending procedural Dawn has no host pixels to replace.
            debug_assert!(self.oneiron && self.wallpaper_settings.is_dawn_procedural() && settings.is_dawn_procedural());
            if let Some(renderer) = &mut self.renderer && settings.dawn_seed != self.wallpaper_settings.dawn_seed {
                renderer.set_dawn_procedural_seed(settings.dawn_seed)?;
            }
        }
        if !self.oneiron { self.content_glass.borrow_mut().retire(); }
        self.oneiron = true;
        self.video = None;
        self.pending_video = None;
        self.background = None;
        self.video_has_frame = false;
        self.wallpaper_settings = settings.clone();
        self.settle_svg_clock();
        // Authored SVG frames advance via the host playback, outside the shader clock.
        self.static_wallpaper = !settings.is_dawn_procedural();
        self.underlay = AcceptedUnderlay::default();
        self.ui_store.save_wallpaper(settings)
            .map_err(|error| format!("背景已应用，保存失败：{error}"))
    }
    pub(super) fn moving(&self) -> bool {
        self.video.is_none() && self.active && !self.paused && !self.closing && !self.preferences.reduced_motion
            && !self.preferences.forced_colors && self.renderer.as_ref().is_some_and(Renderer::motion_running)
    }
    fn media_playing(&self) -> bool {
        self.renderer.is_some() && self.active && !self.paused && !self.closing && !self.preferences.reduced_motion && !self.preferences.forced_colors
    }
    fn poll_video(&mut self) -> Result<(), String> {
        if self.closing { return Ok(()); }
        let playing = self.media_playing();
        if let Some(video) = &mut self.video {
            if let Some(frame) = video.poll_frame(self.started.elapsed(), playing)? { self.pending_video = Some(frame); }
        }
        Ok(())
    }
    fn settle_svg_clock(&mut self) -> Option<f64> {
        let playing = self.media_playing() && self.reported_frame && self.error.is_none();
        let now = self.started.elapsed();
        self.svg.as_mut().map(|svg| svg.advance(now, playing))
    }
    pub(super) fn settle_clock(&mut self) {
        self.settle_svg_clock();
        if let Err(error) = self.poll_video() { self.fail(error); }
        let running = self.moving();
        let seconds = self.clock.advance(self.started.elapsed(), running);
        if let Some(renderer) = &mut self.renderer { renderer.set_scene_time(seconds); }
    }
    pub(super) fn collect_content_glass(&self, window: &Window) -> bool {
        !self.preferences.forced_colors && window.is_visible() && !self.closing && self.error.is_none()
    }
    pub(super) fn advance_attachment(&mut self, window: &Window) {
        let picker = self.picker.borrow();
        self.attachment.borrow_mut().advance(window.is_visible() && !self.closing && !self.composer_hidden, self.active,
            picker.is_pending(), picker.is_busy() && !picker.is_pending(),
            self.preferences.reduced_motion, self.preferences.forced_colors);
    }
    pub(super) fn window_changed(&mut self, window: &Window) {
        self.update_window(window);
        self.advance_attachment(window);
    }
    pub(super) fn update_window(&mut self, window: &Window) {
        if self.closing { return; }
        // A hidden window may skip prepaint entirely.
        if !self.collect_content_glass(window) { self.content_glass.borrow_mut().retire(); }
        let (logical, scale) = scroll_viewport(window);
        let active = window.is_window_active() && window.is_visible();
        if logical != self.logical_size || scale != self.scale || active != self.active {
            if logical != self.logical_size || scale != self.scale {
                *self.bounds.borrow_mut() = None;
                self.attachment.borrow_mut().geometry = None;
            }
            self.cancel_panel();
            self.settle_clock();
            self.logical_size = logical; self.scale = scale; self.active = active;
            let edit = self.panel.reflow(logical); self.apply(edit);
            self.settle_clock();
        }
        if active && !self.closing {
            let now = Instant::now();
            let dt = self.scroll_last.take().map_or(0.0, |last| now.duration_since(last).as_secs_f64());
            self.panel.advance_scroll(dt, logical, !self.preferences.reduced_motion && !self.preferences.forced_colors);
            if self.panel.motion_animating() { self.scroll_last = Some(now); }
        } else {
            self.panel.settle_motion(logical);
            self.scroll_last = None;
        }
    }
    fn needs_non_status_frame(&self) -> bool {
        !self.closing && !self.preferences.forced_colors && self.error.is_none()
            && (self.page_animating || ((self.oneiron || self.options.ui_lights) && self.topbar.borrow().animating)
                || self.sidebar.borrow().animating || self.panel.motion_animating() || self.attachment.borrow().needs_frame()
                || self.pending_video.is_some() || self.moving()
                || ((self.video.is_none() || self.video_has_frame) && self.renderer.as_ref().is_some_and(|r| r.needs_frame(false))))
    }
}

pub(super) fn scroll_viewport(window: &Window) -> ((u32, u32), f32) {
    let viewport = window.viewport_size();
    ((f32::from(viewport.width).round().max(1.0) as u32,
      f32::from(viewport.height).round().max(1.0) as u32), window.scale_factor())
}

pub(super) fn schedule_tick(window: &Window, graphics: &Graphics, workspace: gpui::EntityId) {
    { let mut state = graphics.borrow_mut(); if state.tick_pending || state.closing { return; } state.tick_pending = true; }
    let graphics = graphics.clone();
    window.on_next_frame(move |window, cx| {
        let (failed, redraw, workspace_tick, video_tick) = {
            let mut state = graphics.borrow_mut(); state.tick_pending = false;
            if state.closing { return; }
            if let Err(error) = state.poll_video() { state.fail(error); }
            let error = state.registration_error.as_ref().and_then(|error| error.borrow().clone());
            if let Some(error) = error { state.fail(error); }
            let video_tick = state.video.as_ref().is_some_and(|video| video.needs_tick(state.media_playing()));
            let sidebar = state.sidebar.borrow();
            // Status demand already excludes disabled lamp-only motion. This
            // wakeup still drives picker, disclosure and ordinary hover feedback.
            let workspace_tick = (state.status_animating || sidebar.session_hover_tick
                || state.dock_close_lights.animating()) && !state.panel.is_open()
                && !state.preferences.reduced_motion && !state.preferences.forced_colors
                && window.is_visible() && window.is_window_active();
            // Startup restore can change the mode after prepaint, even in an idle window.
            let redraw = state.lights_need_prepaint || state.needs_non_status_frame();
            (state.error.is_some(), redraw, workspace_tick, video_tick)
        };
        if failed { shutdown::request(&graphics, &cx.to_async()); return; }
        schedule_svg(window, cx, &graphics);
        if redraw { window.refresh(); }
        // Same single pending callback, without forcing GPUI to discard cached view paint.
        else if workspace_tick { cx.notify(workspace); }
        else if video_tick { schedule_tick(window, &graphics, workspace); }
    });
}

fn schedule_svg(window: &Window, cx: &App, graphics: &Graphics) {
    {
        let mut state = graphics.borrow_mut();
        if state.svg_task_running || !svg_visible(window, &state) || !state.svg.as_ref().is_some_and(SvgFrames::needs_samples) { return; }
        state.settle_svg_clock();
        state.svg_task_running = true;
    }
    let graphics = Rc::downgrade(graphics);
    window.spawn(cx, async move |cx| {
        loop {
            // One worker and at most one ready raster. Late frames are skipped
            // rather than queued; the existing executor does all SVG work.
            cx.background_executor().timer(std::time::Duration::from_millis(33)).await;
            let Some(state) = graphics.upgrade() else { return; };
            let sample = cx.update(|window, _| {
                let mut state = state.borrow_mut();
                if !svg_visible(window, &state) { return None; }
                let seconds = state.settle_svg_clock()?;
                let svg = state.svg.as_ref()?;
                if !svg.needs_samples() { return None; }
                Some((svg.pending.is_none() && seconds > svg.uploaded).then(|| (svg.source.clone(), svg.epoch, seconds)))
            });
            let Ok(Some(sample)) = sample else { state.borrow_mut().svg_task_running = false; return; };
            drop(state);
            let Some((source, epoch, seconds)) = sample else { continue; };
            let worker_source = source.clone();
            let frame = cx.background_executor().spawn(async move { worker_source.rasterize(seconds) }).await;
            let Some(state) = graphics.upgrade() else { return; };
            let publish = cx.update(|window, _| {
                let mut state = state.borrow_mut();
                if !svg_visible(window, &state) { return; }
                let Some(svg) = state.svg.as_mut() else { return; };
                if !Arc::ptr_eq(&svg.source, &source) || svg.epoch != epoch { return; }
                match frame {
                    Ok(frame) => { svg.pending = Some((seconds, frame)); window.refresh(); }
                    Err(error) => {
                        // Preserve the last good background, and end this playback only.
                        state.svg = None;
                        eprintln!("[pion-native] SVG playback stopped: {error}");
                    }
                }
            });
            if publish.is_err() { state.borrow_mut().svg_task_running = false; return; }
        }
    }).detach();
}

fn svg_visible(window: &Window, state: &GraphicsState) -> bool {
    state.reported_frame && state.error.is_none() && state.media_playing()
        && window.is_visible() && window.is_window_active()
}
