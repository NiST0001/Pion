//! GPUI owns the window, input/IME and presentation; raytrace supplies the material.
use std::{cell::RefCell, rc::Rc, sync::Arc, time::Instant};
use gpui::{prelude::*, div, px, size, App, Bounds, Context, Entity, FocusHandle, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Point, Render, ScrollEvent,
    Window, WindowBounds, WindowOptions, WindowingModes};
use gpui_wgpu::{register_frame_underlay, DeviceErrorState, FramePhase, TextOutline, TextOutlineRegion, UnderlayFrame, wgpu};
use raw_window_handle::HasWindowHandle;
use pion_raytrace_lab::{glass_surface::GlassSurface, ui_material::{UiEmission, UiMaterialSnapshot}, panel::{Control, Panel, PanelDraw, PanelEdit, PanelKey},
    preferences::Preferences, renderer::{RenderOptions, Renderer}};
use pion_ui::effects::motion::MotionClock;
use crate::{background_image::DecodedBackground, background_video::{VideoConfig, VideoFrame, VideoSource}, composer_view::{AttachmentControl, ComposerBounds, MainView}, controls::GlassButtonState, system::file_picker::{self, LocalFilePicker, Picker}};

type Graphics = Rc<RefCell<GraphicsState>>;
struct GraphicsState {
    renderer: Option<Renderer>,
    background: Option<DecodedBackground>,
    video: Option<VideoSource>,
    pending_video: Option<VideoFrame>,
    video_has_frame: bool,
    video_frame_reports: u8,
    tick_pending: bool,
    gpu_errors: Option<Arc<DeviceErrorState>>,
    gpu_device: Option<wgpu::Device>,
    registration_error: Option<Rc<RefCell<Option<String>>>>,
    error_generation: u64,
    error: Option<String>,
    format: Option<wgpu::TextureFormat>,
    bounds: ComposerBounds,
    text_bounds: ComposerBounds,
    attachment: AttachmentControl,
    picker: Picker,
    logical_size: (u32, u32),
    scale: f32,
    active: bool,
    paused: bool,
    closing: bool,
    finished: bool,
    reported_frame: bool,
    started: Instant,
    scroll_last: Option<Instant>,
    clock: MotionClock,
    preferences: Preferences,
    options: RenderOptions,
    panel: Panel,
}
impl GraphicsState {
    fn moving(&self) -> bool {
        self.video.is_none() && self.active && !self.paused && !self.closing && !self.preferences.reduced_motion
            && !self.preferences.forced_colors && self.renderer.as_ref().is_none_or(Renderer::motion_running)
    }
    fn media_playing(&self) -> bool {
        self.active && !self.paused && !self.closing && !self.preferences.reduced_motion && !self.preferences.forced_colors
    }
    fn poll_video(&mut self) -> Result<(), String> {
        let playing = self.media_playing();
        if let Some(video) = &mut self.video {
            if let Some(frame) = video.poll_frame(self.started.elapsed(), playing)? { self.pending_video = Some(frame); }
        }
        Ok(())
    }
    fn settle_clock(&mut self) {
        if let Err(error) = self.poll_video() { self.fail(error); }
        let running = self.moving();
        let seconds = self.clock.advance(self.started.elapsed(), running);
        if let Some(renderer) = &mut self.renderer { renderer.set_scene_time(seconds); }
    }
    fn apply(&mut self, edit: Option<PanelEdit>) {
        let Some(edit) = edit else { return; };
        self.settle_clock();
        if edit.control == Control::Paused { self.paused = edit.value > 0.5; }
        if edit.control == Control::Defaults { self.paused = false; }
        if let Some(renderer) = &mut self.renderer {
            if let Err(error) = renderer.apply_panel_edit(edit) { self.fail(error); }
        }
        self.settle_clock();
    }
    fn cancel_panel(&mut self) { let edit = self.panel.cancel_drag(); self.apply(edit); }
    fn fail(&mut self, error: String) {
        if self.error.is_none() { eprintln!("[pion-native] graphics stopped: {error}"); self.error = Some(error); }
    }
    fn update_window(&mut self, window: &Window) {
        let viewport = window.viewport_size();
        let logical = (f32::from(viewport.width).round().max(1.0) as u32,
            f32::from(viewport.height).round().max(1.0) as u32);
        let scale = window.scale_factor();
        let active = window.is_window_active() && window.is_visible();
        {
            let picker = self.picker.borrow();
            self.attachment.borrow_mut().advance(window.is_visible() && !self.closing, active,
                picker.is_pending(), picker.is_busy() && !picker.is_pending(),
                self.preferences.reduced_motion, self.preferences.forced_colors);
        }
        if logical != self.logical_size || scale != self.scale || active != self.active {
            if logical != self.logical_size || scale != self.scale {
                *self.text_bounds.borrow_mut() = None;
                self.attachment.borrow_mut().geometry = None;
            }
            self.cancel_panel();
            self.settle_clock();
            self.logical_size = logical; self.scale = scale; self.active = active;
            let edit = self.panel.reflow(logical); self.apply(edit);
            self.settle_clock();
        }
        if active {
            let now = Instant::now();
            let dt = self.scroll_last.replace(now).map_or(0.0, |last| now.duration_since(last).as_secs_f64());
            self.panel.advance_scroll(dt, logical, !self.preferences.reduced_motion && !self.preferences.forced_colors);
        } else { self.panel.cancel_scrolling(); }
        if !self.panel.scroll_animating() { self.scroll_last = None; }
    }
    fn draw(&mut self, frame: UnderlayFrame<'_>) -> Result<(), String> {
        if let Some(error) = &self.error { return Err(error.clone()); }
        if self.closing { return Err("window graphics are closing".into()); }
        if frame.context.device_lost() { return Err("GPUI GPU device lost; original resources retained for shutdown".into()); }
        if let Some(errors) = &self.gpu_errors {
            if let Some(error) = errors.observe_error(&mut self.error_generation) { return Err(error); }
        }
        if let Some(renderer) = &self.renderer {
            if !renderer.uses_device(&frame.context.device) || self.format != Some(frame.format) {
                return Err("shared GPU identity changed; original renderer retained".into());
            }
        } else {
            if frame.phase != FramePhase::Underlay { return Err("overlay preceded material initialization".into()); }
            self.gpu_device = Some((*frame.context.device).clone());
            self.gpu_errors = Some(frame.context.errors().clone());
            self.error_generation = frame.context.errors().current_generation();
            let renderer = pollster::block_on(Renderer::new_shared(&frame.context.adapter,
                (*frame.context.device).clone(), (*frame.context.queue).clone(), frame.size.0, frame.size.1,
                frame.format, self.options, self.preferences.diagnostics))?;
            self.renderer = Some(renderer); self.format = Some(frame.format);
            if let Some(background) = &self.background {
                self.renderer.as_mut().expect("initialized material renderer")
                    .set_image_background(background.width, background.height, &background.rgba)?;
            }
            self.background = None;
            let exposure = self.renderer.as_ref().expect("initialized material renderer").panel_values(self.paused).exposure;
            eprintln!("[pion-native] GPUI and raytrace share one device and surface; local composer only; default EV={exposure:.1}");
        }
        self.settle_clock();
        if let Some(error) = &self.error { return Err(error.clone()); }
        let moving = self.moving();
        let renderer = self.renderer.as_mut().expect("initialized material renderer");
        if frame.phase == FramePhase::Underlay {
            *frame.text_outline = if self.preferences.forced_colors { None } else {
                physical_text_region(*self.text_bounds.borrow(), self.scale, frame.size)
                    .map(|region| TextOutline { region, radius: self.scale })
            };
            renderer.resize(frame.size.0, frame.size.1)?;
            if let Some(media) = self.pending_video.take() {
                renderer.update_media_background(media.source, media.sequence, media.width, media.height, &media.rgba)?;
                self.video_has_frame = true;
                if self.video_frame_reports < 2 {
                    eprintln!("[pion-native] video source={} frame={} pts={:.6} accepted for background/rear plane", media.source, media.sequence, media.pts_seconds);
                    self.video_frame_reports += 1;
                }
            }
            // Match GPUI's logical-to-physical mapping exactly, including fractional DPI.
            let viewport = [frame.size.0 as f32 / self.scale, frame.size.1 as f32 / self.scale];
            let measured = *self.bounds.borrow();
            if let Some(bounds) = measured.filter(|b| b.size.width > px(0.) && b.size.height > px(0.) && (self.video.is_none() || self.video_has_frame)) {
                renderer.set_glass_surface(GlassSurface {
                    x: bounds.origin.x.into(), y: bounds.origin.y.into(),
                    width: bounds.size.width.into(), height: bounds.size.height.into(),
                    viewport_width: viewport[0], viewport_height: viewport[1],
                    corner_radius: f32::from(bounds.size.width.min(bounds.size.height)) * 0.5,
                })?;
                let control = self.attachment.borrow();
                let ui_material = control.geometry.map_or(UiMaterialSnapshot::default(), |geometry| {
                    let button = geometry.glass;
                    let icon = geometry.icon;
                    UiMaterialSnapshot {
                        glass: Some(GlassSurface {
                            x: button.origin.x.into(), y: button.origin.y.into(),
                            width: button.size.width.into(), height: button.size.height.into(),
                            viewport_width: viewport[0], viewport_height: viewport[1],
                            corner_radius: f32::from(button.size.width.min(button.size.height)) * 0.5,
                        }),
                        emission: Some(UiEmission {
                            center: [f32::from(icon.origin.x + icon.size.width * 0.5), f32::from(icon.origin.y + icon.size.height * 0.5)],
                            viewport,
                            rotation: geometry.frame.rotation, scale: geometry.frame.scale, size: icon.size.width.into(),
                            power: geometry.frame.emission,
                        }),
                    }
                });
                renderer.set_ui_materials(ui_material)?;
                renderer.render_into(moving || control.needs_frame(), &PanelDraw::default(), self.scale,
                    self.preferences.forced_colors, frame.target, frame.view)?;
            } else {
                // No layout means no experimental glass or guessed input geometry is shown.
                let mut encoder = frame.context.device.create_command_encoder(&Default::default());
                { let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: frame.view, depth_slice: None,
                        resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                    ..Default::default()
                }); }
                frame.context.queue.submit(Some(encoder.finish()));
            }
        } else {
            let values = renderer.panel_values(self.paused);
            let panel = self.panel.draw(self.logical_size, &values, self.preferences.forced_colors);
            renderer.render_overlay(frame.view, &panel, self.scale)?;
            if !self.reported_frame {
                self.reported_frame = true;
                eprintln!("[pion-native] shared glass/GPUI frame submitted at {}x{}; business backend disabled", frame.size.0, frame.size.1);
            }
        }
        Ok(())
    }
    fn needs_frame(&self) -> bool {
        !self.closing && !self.preferences.forced_colors && self.error.is_none()
            && (self.panel.scroll_animating() || self.attachment.borrow().needs_frame() || self.pending_video.is_some() || self.moving() || ((self.video.is_none() || self.video_has_frame) && self.renderer.as_ref().is_some_and(|r| r.needs_frame(false))))
    }
    /// Synchronous barrier: an unknown completion retains this call stack, App and native window.
    fn finish(&mut self) {
        if self.finished { return; }
        self.closing = true;
        if let Some(video) = &mut self.video {
            if let Err(error) = video.finish_blocking() { retain_unknown(&error); }
            let error = video.error();
            if let Some(error) = error { self.fail(error); }
        }
        let completion = if let Some(renderer) = &self.renderer { renderer.finish() }
            else if let Some(device) = &self.gpu_device {
                device.poll(wgpu::PollType::wait_indefinitely()).map(|_| None).map_err(|error| format!("GPU initialization completion unknown: {error}"))
            } else { Ok(None) };
        match completion {
            Ok(error) => { if let Some(error) = error { self.fail(error); } }
            Err(error) => retain_unknown(&error),
        }
        if let Some(errors) = &self.gpu_errors {
            if errors.device_lost() { retain_unknown("GPUI device lost; completion remains unknown"); }
            let error = errors.observe_error(&mut self.error_generation);
            if let Some(error) = error { self.fail(error); }
        }
        self.finished = true;
    }
}

/// Convert the measured editor box to an outward-rounded, framebuffer-clipped region.
fn physical_text_region(bounds: Option<Bounds<gpui::Pixels>>, scale: f32, frame: (u32, u32)) -> Option<TextOutlineRegion> {
    let bounds = bounds?;
    let x = f64::from(f32::from(bounds.origin.x));
    let y = f64::from(f32::from(bounds.origin.y));
    let width = f64::from(f32::from(bounds.size.width));
    let height = f64::from(f32::from(bounds.size.height));
    let scale = f64::from(scale);
    if ![x, y, width, height, scale].iter().all(|value| value.is_finite())
        || width <= 0.0 || height <= 0.0 || scale <= 0.0 { return None; }
    let left = (x * scale).floor().clamp(0.0, f64::from(frame.0)) as u32;
    let top = (y * scale).floor().clamp(0.0, f64::from(frame.1)) as u32;
    let right = ((x + width) * scale).ceil().clamp(0.0, f64::from(frame.0)) as u32;
    let bottom = ((y + height) * scale).ceil().clamp(0.0, f64::from(frame.1)) as u32;
    (right > left && bottom > top).then(|| TextOutlineRegion {
        origin: [left, top], size: [right - left, bottom - top],
    })
}

fn retain_unknown(error: &str) -> ! {
    eprintln!("[pion-native] {error}; retaining PID {} and its GPUI/GPU resources", std::process::id());
    loop { std::thread::park(); }
}

struct RootView {
    content: Entity<MainView>,
    graphics: Graphics,
    panel_focus: FocusHandle,
}
fn position(p: Point<gpui::Pixels>) -> [f32; 2] { [p.x.into(), p.y.into()] }
impl RootView {
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str(); let mods = event.keystroke.modifiers;
        if key == "f12" && !mods.modified() && !event.is_held {
            let open = {
                let mut g = self.graphics.borrow_mut(); g.cancel_panel();
                let edit = g.panel.toggle(); g.apply(edit); g.panel.is_open()
            };
            self.content.update(cx, |view, cx| view.set_panel_open(open, window, cx));
            if open { window.focus(&self.panel_focus, cx); }
            cx.stop_propagation(); cx.notify(); return;
        }
        let mut g = self.graphics.borrow_mut();
        if !g.panel.is_open() { return; }
        cx.stop_propagation();
        if mods.control || mods.alt || mods.platform { return; }
        if key == "escape" {
            if g.panel.is_dragging() { g.cancel_panel(); }
            else {
                let edit = g.panel.toggle(); g.apply(edit); drop(g);
                self.content.update(cx, |view, cx| view.set_panel_open(false, window, cx));
            }
            cx.notify(); return;
        }
        let action = match key {
            "tab" => PanelKey::Tab, "left" => PanelKey::Left, "right" => PanelKey::Right,
            "up" => PanelKey::Up, "down" => PanelKey::Down, "home" => PanelKey::Home,
            "end" => PanelKey::End, "insert" => PanelKey::Insert, "delete" => PanelKey::Delete,
            "i" => PanelKey::Interpolation, "enter" | "space" => PanelKey::Activate, _ => return,
        };
        if key == "tab" { g.cancel_panel(); }
        if let Some(renderer) = &g.renderer {
            let values = renderer.panel_values(g.paused); let size = g.logical_size;
            let edit = g.panel.key(action, mods.shift, &values, size); g.apply(edit);
        }
        cx.notify();
    }
    fn down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let mut g = self.graphics.borrow_mut();
        if !g.panel.is_open() { return; }
        cx.stop_propagation();
        if event.button == MouseButton::Right { g.cancel_panel(); }
        else if event.button == MouseButton::Left && !g.panel.is_dragging() {
            if let Some(renderer) = &g.renderer {
                let values = renderer.panel_values(g.paused); let size = g.logical_size;
                let (_, edit) = g.panel.pointer_down(position(event.position), size, &values); g.apply(edit);
            }
        }
        cx.notify();
    }
    fn up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let mut g = self.graphics.borrow_mut();
        if !g.panel.is_open() { return; }
        cx.stop_propagation();
        if event.button == MouseButton::Left {
            let size = g.logical_size; let edit = g.panel.pointer_up(position(event.position), size); g.apply(edit);
        }
        cx.notify();
    }
    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let mut g = self.graphics.borrow_mut();
        if g.panel.is_dragging() {
            let size = g.logical_size; let edit = g.panel.pointer_move(position(event.position), size); g.apply(edit); cx.notify();
        }
    }
    fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let mut g = self.graphics.borrow_mut();
        if g.panel.is_open() {
            cx.stop_propagation(); let size = g.logical_size;
            let precise = crate::controls::precise_scroll(event) || g.preferences.reduced_motion || g.preferences.forced_colors;
            if g.panel.scroll_smooth_at(-f32::from(event.delta.pixel_delta(px(20.)).y), position(event.position), size, precise) {
                if g.scroll_last.is_none() { g.scroll_last = Some(Instant::now()); }
                cx.notify();
            }
        }
    }
}
impl Render for RootView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.graphics.borrow_mut().update_window(window);
        schedule_tick(window, &self.graphics);
        div().id("glass-workspace").size_full().track_focus(&self.panel_focus)
            .capture_key_down(cx.listener(Self::key))
            .capture_any_mouse_down(cx.listener(Self::down))
            .capture_any_mouse_up(cx.listener(Self::up))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_exit(cx.listener(|this, _: &gpui::MouseExitEvent, _, cx| { this.graphics.borrow_mut().cancel_panel(); cx.notify(); }))
            .on_scroll(cx.listener(Self::scroll))
            .child(self.content.clone())
    }
}

fn schedule_tick(window: &Window, graphics: &Graphics) {
    { let mut state = graphics.borrow_mut(); if state.tick_pending || state.closing { return; } state.tick_pending = true; }
    let graphics = graphics.clone();
    window.on_next_frame(move |window, cx| {
        let (failed, redraw, video_tick) = {
            let mut state = graphics.borrow_mut(); state.tick_pending = false;
            if let Err(error) = state.poll_video() { state.fail(error); }
            let error = state.registration_error.as_ref().and_then(|error| error.borrow().clone());
            if let Some(error) = error { state.fail(error); }
            let video_tick = state.video.as_ref().is_some_and(|video| video.needs_tick(state.media_playing()));
            (state.error.is_some(), state.needs_frame(), video_tick)
        };
        if failed { cx.quit(); }
        else if redraw { window.refresh(); }
        else if video_tick { schedule_tick(window, &graphics); }
    });
}

struct CloseGuard(Option<Box<dyn FnOnce()>>);
impl Drop for CloseGuard { fn drop(&mut self) { if let Some(close) = self.0.take() { close(); } } }

pub fn run_with_preferences(options: RenderOptions, preferences: Preferences, background: Option<DecodedBackground>, video: Option<VideoConfig>, on_close: impl FnOnce() + 'static) -> Result<(), String> {
    let _close = CloseGuard(Some(Box::new(on_close)));
    options.validate()?;
    if background.is_some() && video.is_some() { return Err("background image and video are mutually exclusive".into()); }
    let video = video.map(VideoSource::start).transpose()?;
    let bounds: ComposerBounds = Rc::new(RefCell::new(None));
    let text_bounds: ComposerBounds = Rc::new(RefCell::new(None));
    let attachment = Rc::new(RefCell::new(GlassButtonState::default()));
    let picker = Rc::new(RefCell::new(LocalFilePicker::default()));
    let graphics = Rc::new(RefCell::new(GraphicsState {
        renderer: None, background, video, pending_video: None, video_has_frame: false, video_frame_reports: 0, tick_pending: false, gpu_errors: None, gpu_device: None, registration_error: None, error_generation: 0, error: None, format: None,
        bounds: bounds.clone(), text_bounds: text_bounds.clone(), attachment: attachment.clone(), picker: picker.clone(), logical_size: (1280, 800), scale: 1.0, active: true, paused: false,
        closing: false, finished: false, reported_frame: false, started: Instant::now(), scroll_last: None, clock: MotionClock::default(), preferences, options,
        panel: Panel::default(),
    }));
    let state = graphics.clone();
    let registration = Rc::new(RefCell::new(None)); let app_registration = registration.clone();
    gpui_platform::linux(WindowingModes::WAYLAND).with_assets(()).run(move |cx: &mut App| {
        gpui_base::init(cx); cx.set_reduce_motion(preferences.reduced_motion);
        let quit_state = state.clone();
        cx.on_app_quit(move |cx| {
            // Keep the App/window and the original Portal receiver before GPUI's timed shutdown.
            let picker = quit_state.borrow().picker.clone();
            if let Err(error) = file_picker::finish_blocking(&picker, cx.foreground_executor()) { retain_unknown(&error); }
            quit_state.borrow_mut().finish();
            std::future::ready(())
        }).detach();
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let close_state = state.clone(); let frame_state = state.clone();
        let window_state = state.clone();
        let window_options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1280.), px(800.)), cx))),
            window_min_size: Some(size(px(420.), px(240.))), app_id: Some("dev.pion.native".into()),
            ..Default::default()
        };
        let result = cx.open_window(window_options, move |window, cx| {
            window.set_window_title("Pion — Glass UI · F12");
            window.on_window_should_close(cx, move |_, _| {
                // Let the actual chooser finish/cancel while its foreground owner remains alive.
                if close_state.borrow().picker.borrow().is_busy() {
                    eprintln!("[pion-native] finish or cancel the original file chooser before closing");
                    return false;
                }
                close_state.borrow_mut().finish(); true
            });
            match HasWindowHandle::window_handle(window).map_err(|error| error.to_string()).and_then(|handle| {
                register_frame_underlay(handle.as_raw(), move |frame| {
                    let mut state = frame_state.borrow_mut();
                    if let Err(error) = state.draw(frame) { state.fail(error.clone()); anyhow::bail!(error); }
                    Ok(())
                }).map_err(|error| error.to_string())
            }) {
                Ok(guard) => {
                    window_state.borrow_mut().registration_error = Some(guard.error_state());
                    *app_registration.borrow_mut() = Some(guard);
                }
                Err(error) => { window_state.borrow_mut().fail(error); cx.quit(); }
            }
            let content = cx.new(|cx| MainView::new(window, cx, bounds, text_bounds, attachment, picker, preferences.forced_colors));
            let root_graphics = window_state.clone();
            let root = cx.new(|cx| {
                cx.observe_window_activation(window, |this: &mut RootView, window, cx| {
                    this.graphics.borrow_mut().update_window(window); cx.notify();
                }).detach();
                cx.observe_window_bounds(window, |this: &mut RootView, window, cx| {
                    this.graphics.borrow_mut().update_window(window); cx.notify();
                }).detach();
                let visible_state = root_graphics.clone();
                window.observe_window_visibility(move |_, window, _| {
                    visible_state.borrow_mut().update_window(window); window.refresh();
                }).detach();
                RootView { content, graphics: root_graphics, panel_focus: cx.focus_handle() }
            });
            cx.new(|cx| gpui_base::Root::new(root, window, cx))
        });
        if let Err(error) = result { graphics_error(&state, error.to_string()); cx.quit(); }
        cx.activate(true);
    });
    graphics.borrow_mut().finish();
    drop(registration.borrow_mut().take());
    let error = graphics.borrow().error.clone();
    error.map_or(Ok(()), Err)
}
fn graphics_error(state: &Graphics, error: String) { state.borrow_mut().fail(error); }

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::point;

    #[test]
    fn text_region_uses_only_editor_bounds_and_clips_scaled_frame() {
        let editor = Bounds { origin: point(px(40.2), px(-2.0)), size: size(px(100.0), px(22.0)) };
        assert_eq!(physical_text_region(Some(editor), 1.5, (180, 25)), Some(TextOutlineRegion {
            origin: [60, 0], size: [120, 25],
        }));
        // Attachment at x=10 and send at x=190 remain outside this editor region.
        let region = physical_text_region(Some(editor), 1.5, (300, 80)).unwrap();
        assert!(15 < region.origin[0]);
        assert!(285 >= region.origin[0] + region.size[0]);
    }

    #[test]
    fn text_region_rejects_missing_invalid_and_offscreen_layout() {
        assert_eq!(physical_text_region(None, 1.0, (100, 100)), None);
        let bounds = Bounds { origin: point(px(110.0), px(0.0)), size: size(px(10.0), px(10.0)) };
        assert_eq!(physical_text_region(Some(bounds), 1.0, (100, 100)), None);
        assert_eq!(physical_text_region(Some(bounds), f32::NAN, (100, 100)), None);
        let empty = Bounds { origin: point(px(0.0), px(0.0)), size: size(px(0.0), px(10.0)) };
        assert_eq!(physical_text_region(Some(empty), 1.0, (100, 100)), None);
    }
}
