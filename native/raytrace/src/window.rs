// Independent Wayland prototype. No GPUI surface is shared with this process.
use std::{collections::HashSet, ptr::NonNull, sync::Arc, time::Instant};

use pion_ui::effects::motion::MotionClock;

use crate::{appearance::SettingsSnapshot, capture::CaptureOptions, panel::{Control, Panel, PanelEdit, PanelKey}, preferences::Preferences, renderer::{RenderOptions, Renderer}};
use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle, WindowHandle};
use wayland_client::{delegate_noop, protocol::{wl_callback, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_registry, wl_seat, wl_surface}, Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

struct Handles { connection: Connection, surface: wl_surface::WlSurface }
impl HasDisplayHandle for Handles {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let ptr = NonNull::new(self.connection.backend().display_ptr().cast()).ok_or(HandleError::Unavailable)?;
        // The owned connection keeps this display alive for the borrowed handle.
        Ok(unsafe { DisplayHandle::borrow_raw(RawDisplayHandle::Wayland(WaylandDisplayHandle::new(ptr))) })
    }
}
impl HasWindowHandle for Handles {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let ptr = NonNull::new(self.surface.id().as_ptr().cast()).ok_or(HandleError::Unavailable)?;
        // The surface is destroyed only after the renderer and its owned handle are dropped.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Wayland(WaylandWindowHandle::new(ptr))) })
    }
}

struct Output { name: u32, proxy: wl_output::WlOutput, scale: i32, entered: bool }
struct State {
    compositor: Option<wl_compositor::WlCompositor>, wm: Option<xdg_wm_base::XdgWmBase>,
    surface: Option<wl_surface::WlSurface>, xdg: Option<xdg_surface::XdgSurface>, top: Option<xdg_toplevel::XdgToplevel>,
    seat: Option<(u32, wl_seat::WlSeat)>, keyboard: Option<wl_keyboard::WlKeyboard>, focused: bool,
    pointer: Option<wl_pointer::WlPointer>, pointer_focused: bool, pointer_position: Option<(f64, f64)>,
    started: Instant, clock: MotionClock, scene_time: f64,
    scroll_last: Option<Instant>, axis: VerticalAxisFrame,
    outputs: Vec<Output>, preferred_scale: Option<i32>, scale: i32,
    desired: (u32, u32), pending_size: (u32, u32), suspended: bool, pending_suspended: bool,
    configured: bool, resized: bool, dirty: bool, urgent: bool, paused: bool, callback: Option<wl_callback::WlCallback>, callback_urgent_used: bool,
    running: bool, error: Option<String>, renderer: Option<Renderer>, options: RenderOptions,
    capture: Option<CaptureOptions>, comparison: bool,
    preferences: Preferences, panel: Panel, held: HashSet<u32>,
    drag_snapshot: Option<SettingsSnapshot>,
}
impl State {
    fn effective_scale(&self) -> i32 {
        self.preferred_scale.unwrap_or_else(|| self.outputs.iter().filter(|o| o.entered).map(|o| o.scale).max().unwrap_or(1)).max(1)
    }
    fn animating(&self) -> bool {
        self.running && self.configured && self.focused && !self.suspended && !self.paused
            && !self.preferences.reduced_motion && !self.preferences.forced_colors
            && !self.renderer.as_ref().is_some_and(|r| r.is_dragging() || !r.motion_running())
    }
    fn settle_clock(&mut self) {
        let running = self.animating();
        self.scene_time = self.clock.advance(self.started.elapsed(), running);
        if let Some(renderer) = self.renderer.as_mut() { renderer.set_scene_time(self.scene_time); }
    }
    fn cancel_drag(&mut self) {
        self.settle_clock();
        if let Some(r) = self.renderer.as_mut() {
            if r.is_dragging() { r.end_drag(false); self.dirty = true; }
        }
        self.settle_clock();
    }
    fn uv(&self) -> Option<[f32; 2]> {
        let (x, y) = self.pointer_position?;
        let (w, h) = self.desired;
        if w == 0 || h == 0 || !x.is_finite() || !y.is_finite() { return None; }
        Some([(x / f64::from(w)) as f32, (y / f64::from(h)) as f32])
    }
    fn position(&self) -> Option<[f32; 2]> {
        let (x, y) = self.pointer_position?;
        if x.is_finite() && y.is_finite() { Some([x as f32, y as f32]) } else { None }
    }
    fn apply_edit(&mut self, edit: Option<PanelEdit>) -> bool {
        let Some(edit) = edit else { return false; };
        if !self.running { return false; }
        self.dirty = true; self.urgent = true;
        self.settle_clock();
        if edit.control == Control::Paused { self.paused = edit.value > 0.5; }
        if edit.control == Control::Defaults && self.renderer.as_ref().is_some_and(|r| r.selected_target() == 0) { self.paused = false; }
        if let Some(r) = self.renderer.as_mut() {
            if let Err(e) = r.apply_panel_edit(edit) { self.error = Some(e); self.running = false; }
        }
        self.settle_clock();
        self.running
    }
    fn finish_panel_drag(&mut self, committed: bool) {
        let Some(before) = self.drag_snapshot.take() else { return; };
        if !committed && self.running
            && self.renderer.as_ref().is_some_and(|r| r.settings_snapshot(self.paused) != before)
        {
            // Restore sparse sources as well as values on capture cancellation.
            self.settle_clock();
            self.paused = before.globals.iter().any(|edit| edit.control == Control::Paused && edit.value > 0.5);
            if let Some(r) = self.renderer.as_mut() {
                if let Err(e) = r.restore_settings(&before) { self.error = Some(e); self.running = false; }
            }
            self.settle_clock();
        }
        self.dirty = true; self.urgent = true;
    }
    fn cancel_panel(&mut self) {
        let _ = self.panel.cancel_drag();
        self.finish_panel_drag(false);
        self.scroll_last = None;
        self.axis = VerticalAxisFrame::default();
    }
    fn flush_axis(&mut self) {
        let Some((delta, precise)) = std::mem::take(&mut self.axis).finish() else { return; };
        if !self.running || !self.configured || self.suspended || !self.focused || !self.pointer_focused { return; }
        let Some(pos) = self.position() else { return; };
        let direct = precise || self.preferences.reduced_motion || self.preferences.forced_colors;
        if self.panel.scroll_smooth_at(delta, pos, self.desired, direct) {
            if self.panel.motion_animating() { self.scroll_last.get_or_insert_with(Instant::now); }
            else { self.scroll_last = None; }
            self.dirty = true;
            self.urgent = true;
        }
    }
    fn update_scale(&mut self) {
        let scale = self.effective_scale();
        if self.scale != scale { self.cancel_panel(); self.cancel_drag(); self.scale = scale; self.resized = true; self.dirty = true; self.urgent = true; }
    }
    fn draw(&mut self, conn: &Connection, qh: &QueueHandle<Self>) -> Result<(), String> {
        self.settle_clock();
        if !self.running || !self.configured || self.suspended {
            self.dirty |= self.panel.settle_motion(self.desired);
            self.scroll_last = None; return Ok(());
        }
        let (w, h) = self.desired;
        let scale = self.scale as u32;
        let width = w.checked_mul(scale).ok_or("buffer width overflow")?;
        let height = h.checked_mul(scale).ok_or("buffer height overflow")?;
        if width == 0 || height == 0 { return Ok(()); }
        let surface = self.surface.as_ref().ok_or("missing Wayland surface")?;
        if self.renderer.is_none() {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::VULKAN, ..wgpu::InstanceDescriptor::new_without_display_handle() });
            let handles = Arc::new(Handles { connection: conn.clone(), surface: surface.clone() });
            let gpu_surface = instance.create_surface(handles).map_err(|e| format!("Wayland GPU surface: {e}"))?;
            let mut renderer = pollster::block_on(Renderer::new(instance, gpu_surface, width, height, self.options))?;
            if !self.preferences.forced_colors {
                // Use the same procedural dawn and default seed as the GPUI wallpaper.
                renderer.set_dawn_procedural_background(619)?;
            }
            if self.comparison { renderer.apply_panel_edit(PanelEdit::scalar(Control::Glass, 0.0))?; }
            if let Some(capture) = &self.capture { renderer.request_capture(capture.clone())?; }
            self.renderer = Some(renderer);
            self.resized = false;
            self.dirty = true;
        }
        let panel_active = self.focused && self.pointer_focused;
        if !panel_active {
            self.dirty |= self.panel.settle_motion(self.desired);
            self.scroll_last = None;
        }
        // Advance panel motion only when a frame can actually be submitted.
        if !can_submit(self.callback.is_some(), self.urgent, self.callback_urgent_used) { return Ok(()); }
        if panel_active {
            let now = Instant::now();
            let dt = self.scroll_last.take().map_or(0.0, |last| now.duration_since(last).as_secs_f64());
            self.dirty |= self.panel.advance_scroll(dt, self.desired,
                !self.preferences.reduced_motion && !self.preferences.forced_colors);
            if self.panel.motion_animating() { self.scroll_last = Some(now); }
        }
        let animating = self.animating();
        // The existing readback accepts a settled frame at the requested surface size.
        let capture_ready = self.capture.as_ref().is_some_and(|request|
            request.expected_size.is_none_or(|size| size == (width, height)));
        let renderer = self.renderer.as_mut().ok_or("renderer unavailable")?;
        renderer.set_scene_time(self.scene_time);
        if self.resized { renderer.resize(width, height)?; self.resized = false; self.dirty = true; }
        if !self.dirty && !self.panel.motion_animating() && (self.preferences.forced_colors || !renderer.needs_frame(animating)) { return Ok(()); }
        // Integer buffer scale follows actual output events/preferred scale. Fractional-scale
        // and viewporter are deliberately unbound; compositor fractional resampling may blur.
        if surface.version() >= 3 { surface.set_buffer_scale(self.scale); }
        if self.callback.is_none() {
            self.callback = Some(surface.frame(qh, ()));
            self.callback_urgent_used = false;
        } else { self.callback_urgent_used = true; }
        let values = renderer.panel_values(self.paused);
        let panel = self.panel.draw(self.desired, &values, self.preferences.forced_colors);
        renderer.render(animating && !capture_ready, &panel, self.scale as f32, self.preferences.forced_colors)?;
        if capture_ready { self.capture = None; }
        self.dirty = false; self.urgent = false;
        if let Some(top) = &self.top { top.set_title(format!("Pion Raytrace Lab — F12 {} — {}", if self.panel.is_open() { "panel open" } else { "controls" }, if self.paused { "paused" } else if animating { "running" } else { "frozen" })); }
        Ok(())
    }
    fn key(&mut self, key: u32) {
        let shift = self.held.contains(&42) || self.held.contains(&54);
        let modified = shift || [29, 97, 56, 100, 125, 126].iter().any(|k| self.held.contains(k));
        if key == 88 && !modified && self.held.len() == 1 {
            self.cancel_panel(); self.cancel_drag();
            let _ = self.panel.toggle();
            self.dirty = true; self.urgent = true; return;
        }
        if key == 1 {
            if self.panel.is_dragging() { self.cancel_panel(); }
            else if self.panel.is_open() { self.cancel_panel(); let _ = self.panel.toggle(); self.dirty = true; self.urgent = true; }
            else if self.renderer.as_ref().is_some_and(Renderer::is_dragging) { self.cancel_drag(); self.urgent = true; }
            else { self.running = false; }
            return;
        }
        if !self.panel.is_open() || [29, 97, 56, 100, 125, 126].iter().any(|k| self.held.contains(k)) { return; }
        let action = match key { 15 => PanelKey::Tab, 105 => PanelKey::Left, 106 => PanelKey::Right,
            102 => PanelKey::Home, 107 => PanelKey::End, 103 => PanelKey::Up, 108 => PanelKey::Down,
            110 => PanelKey::Insert, 111 => PanelKey::Delete, 23 => PanelKey::Interpolation,
            28 | 57 => PanelKey::Activate, _ => return };
        if key == 15 { self.cancel_panel(); }
        let Some(r) = self.renderer.as_ref() else { return; };
        let values = r.panel_values(self.paused);
        let edit = self.panel.key(action, shift, &values, self.desired);
        if self.drag_snapshot.is_some() && !self.panel.is_dragging() { self.cancel_panel(); }
        else { self.apply_edit(edit); }
        self.dirty = true; self.urgent = true;
    }
}

fn parse_comparison(value: Option<&str>) -> Result<bool, String> {
    match value {
        None | Some("0") => Ok(false),
        Some("1") => Ok(true),
        Some(_) => Err("PION_NATIVE_BACKGROUND_REFERENCE must be 0 or 1".into()),
    }
}

fn can_submit(callback_pending: bool, urgent: bool, urgent_used: bool) -> bool {
    !callback_pending || (urgent && !urgent_used)
}

/// Wayland sends one logical scroll as a group. A detent marker qualifies
/// the pixel axis in that group; it does not add a second scroll delta.
#[derive(Default)]
struct VerticalAxisFrame {
    source: Option<wl_pointer::AxisSource>,
    pixels: Option<f64>,
    discrete: Option<i32>,
    value120: Option<i32>,
}
impl VerticalAxisFrame {
    fn finish(self) -> Option<(f32, bool)> {
        let wheel = matches!(self.source, Some(wl_pointer::AxisSource::Wheel | wl_pointer::AxisSource::WheelTilt))
            || self.discrete.is_some() || self.value120.is_some();
        let value = self.pixels
            .or_else(|| self.value120.map(|v| f64::from(v) * 20.0 / 120.0))
            .or_else(|| self.discrete.map(|v| f64::from(v) * 20.0))? as f32;
        (value.is_finite() && value != 0.0).then_some((value, !wheel))
    }
}

#[cfg(test)]
mod tests {
    use super::{can_submit, completion_result, parse_comparison, CloseGuard, VerticalAxisFrame};
    use wayland_client::protocol::wl_pointer::AxisSource;

    #[test]
    fn axis_frame_classifies_each_packet_without_double_counting_or_sticky_source() {
        let wheel = VerticalAxisFrame { pixels: Some(14.0), discrete: Some(1), ..Default::default() };
        assert_eq!(wheel.finish(), Some((14.0, false)));
        let tilt = VerticalAxisFrame { pixels: Some(-15.0), source: Some(AxisSource::WheelTilt), ..Default::default() };
        assert_eq!(tilt.finish(), Some((-15.0, false)));
        let touch = VerticalAxisFrame { pixels: Some(2.5), source: Some(AxisSource::Finger), ..Default::default() };
        assert_eq!(touch.finish(), Some((2.5, true)));
        assert_eq!(VerticalAxisFrame { value120: Some(30), ..Default::default() }.finish(), Some((5.0, false)));
        assert_eq!(VerticalAxisFrame::default().finish(), None);
    }
    use std::cell::Cell;
    #[test]
    fn comparison_fixture_is_strict_and_opt_in() {
        assert_eq!(parse_comparison(None), Ok(false));
        assert_eq!(parse_comparison(Some("0")), Ok(false));
        assert_eq!(parse_comparison(Some("1")), Ok(true));
        assert!(parse_comparison(Some("")).is_err());
        assert!(parse_comparison(Some("true")).is_err());
    }
    #[test]
    fn completion_keeps_all_independent_errors() {
        assert_eq!(completion_result(Ok(()), None, Ok(())), Ok(()));
        assert_eq!(completion_result(Err("run".into()), Some("gpu".into()), Err("flush".into())), Err("run; gpu; flush".into()));
    }
    #[test]
    fn owner_close_is_exactly_once() {
        let count = Cell::new(0);
        { let mut guard = CloseGuard(Some(|| count.set(count.get() + 1))); guard.close(); }
        assert_eq!(count.get(), 1);
        { let _guard = CloseGuard(Some(|| count.set(count.get() + 1))); }
        assert_eq!(count.get(), 2);
    }
    #[test]
    fn callback_coalesces_motion_and_bounds_urgent_updates() {
        assert!(can_submit(false, false, false));
        assert!(!can_submit(true, false, false));
        assert!(can_submit(true, true, false));
        assert!(!can_submit(true, true, true));
        assert!(can_submit(false, true, false));
    }
}

pub fn run(options: RenderOptions) -> Result<(), String> {
    run_with_preferences(options, Preferences::from_env()?, || {})
}

struct CloseGuard<F: FnOnce()>(Option<F>);
impl<F: FnOnce()> CloseGuard<F> {
    fn close(&mut self) { if let Some(f) = self.0.take() { f(); } }
}
impl<F: FnOnce()> Drop for CloseGuard<F> { fn drop(&mut self) { self.close(); } }

pub fn run_with_preferences(options: RenderOptions, preferences: Preferences, on_close: impl FnOnce()) -> Result<(), String> {
    let mut close = CloseGuard(Some(on_close));
    options.validate()?;
    let capture = CaptureOptions::from_env()?;
    let comparison_value = std::env::var_os("PION_NATIVE_BACKGROUND_REFERENCE");
    let comparison = match comparison_value.as_ref() {
        None => parse_comparison(None)?,
        Some(value) => parse_comparison(Some(value.to_str().ok_or("PION_NATIVE_BACKGROUND_REFERENCE must be 0 or 1")?))?,
    };
    let desired = if comparison { capture.as_ref().and_then(|c| c.expected_size).unwrap_or((1600, 1000)) } else { (1280, 800) };
    let comparison_size = if comparison {
        let w = i32::try_from(desired.0).map_err(|_| "reference width exceeds Wayland limit")?;
        let h = i32::try_from(desired.1).map_err(|_| "reference height exceeds Wayland limit")?;
        if w == 0 || h == 0 { return Err("reference size must be positive".into()); }
        Some((w, h))
    } else { None };
    let conn = Connection::connect_to_env().map_err(|e| format!("Wayland connection: {e}"))?;
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    let registry = conn.display().get_registry(&qh, ());
    let mut s = State { compositor: None, wm: None, surface: None, xdg: None, top: None, seat: None, keyboard: None, focused: false, pointer: None, pointer_focused: false, pointer_position: None, started: Instant::now(), clock: MotionClock::default(), scene_time: 0.0, scroll_last: None, axis: VerticalAxisFrame::default(), outputs: Vec::new(), preferred_scale: None, scale: 1, desired, pending_size: desired, suspended: false, pending_suspended: false, configured: false, resized: false, dirty: true, urgent: true, paused: comparison, callback: None, callback_urgent_used: false, running: true, error: None, renderer: None, options, capture, comparison, preferences, panel: Panel::default(), held: HashSet::new(), drag_snapshot: None };
    let result = (|| -> Result<(), String> {
        queue.roundtrip(&mut s).map_err(|e| format!("Wayland registry: {e}"))?;
        let compositor = s.compositor.as_ref().ok_or("Wayland compositor unavailable")?;
        // Version 3 is needed to communicate integer buffer scale.
        if compositor.version() < 3 { return Err("Wayland compositor lacks buffer scaling".into()); }
        let surface = compositor.create_surface(&qh, ());
        let xdg = s.wm.as_ref().ok_or("xdg shell unavailable")?.get_xdg_surface(&surface, &qh, ());
        let top = xdg.get_toplevel(&qh, ());
        top.set_title("Pion Raytrace Lab".into());
        if let Some((w, h)) = comparison_size {
            top.set_min_size(w, h);
            top.set_max_size(w, h);
        } else {
            top.set_min_size(420, 240);
        }
        top.set_app_id("dev.pion.raytrace-lab".into());
        surface.commit();
        s.surface = Some(surface); s.xdg = Some(xdg); s.top = Some(top);
        eprintln!("[pion-raytrace] standalone Wayland window requested");
        while s.running {
            queue.blocking_dispatch(&mut s).map_err(|e| format!("Wayland dispatch: {e}"))?;
            if let Some(e) = s.error.take() { return Err(e); }
            s.draw(&conn, &qh)?;
        }
        Ok(())
    })();
    // Dispatch/draw errors end the capture without attempting GPU rollback.
    s.running = false;
    s.cancel_panel();
    close.close();
    // Stop issuing work, then wait for the actual device before releasing its surface.
    let finish = match s.renderer.as_ref().map_or(Ok(None), Renderer::finish) {
        Ok(error) => error,
        Err(error) => {
            if let Some(top) = &s.top { top.set_title("Pion Raytrace Lab — GPU completion unknown; resources retained".into()); }
            let _ = conn.flush();
            eprintln!("[pion-raytrace] {error}; retaining this instance (PID {}) and its GPU/Wayland resources", std::process::id());
            if let Err(original) = &result { eprintln!("[pion-raytrace] original error: {original}"); }
            // Keep the exact renderer, connection, proxies and event queue.
            // No clean-close receipt, release, automatic retry or new submission.
            loop { std::thread::park(); }
        }
    };
    drop(s.renderer.take());
    if let Some(pointer) = s.pointer.take() { if pointer.version() >= 3 { pointer.release(); } }
    if let Some(keyboard) = s.keyboard.take() { if keyboard.version() >= 3 { keyboard.release(); } }
    if let Some((_, seat)) = s.seat.take() { if seat.version() >= 5 { seat.release(); } }
    if let Some(top) = s.top.take() { top.destroy(); }
    if let Some(xdg) = s.xdg.take() { xdg.destroy(); }
    if let Some(surface) = s.surface.take() { surface.destroy(); }
    for output in s.outputs.drain(..) { if output.proxy.version() >= 3 { output.proxy.release(); } }
    if let Some(wm) = s.wm.take() { wm.destroy(); }
    drop(registry);
    completion_result(result, finish, conn.flush().map_err(|e| format!("Wayland final flush: {e}")))
}

fn completion_result(run: Result<(), String>, gpu: Option<String>, flush: Result<(), String>) -> Result<(), String> {
    let errors: Vec<_> = [run.err(), gpu, flush.err()].into_iter().flatten().collect();
    if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
}

delegate_noop!(State: ignore wl_compositor::WlCompositor);
impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(s: &mut Self, r: &wl_registry::WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, q: &QueueHandle<Self>) {
        match event {
            wl_registry::Event::Global { name, interface, version } => match interface.as_str() {
                "wl_compositor" if s.compositor.is_none() => s.compositor = Some(r.bind(name, version.min(6), q, ())),
                "xdg_wm_base" if s.wm.is_none() => s.wm = Some(r.bind(name, version.min(6), q, ())),
                "wl_seat" if s.seat.is_none() => s.seat = Some((name, r.bind(name, version.min(8), q, ()))),
                "wl_output" => s.outputs.push(Output { name, proxy: r.bind(name, version.min(3), q, ()), scale: 1, entered: false }),
                _ => {}
            },
            wl_registry::Event::GlobalRemove { name } => {
                if s.seat.as_ref().is_some_and(|(n, _)| *n == name) {
                    s.cancel_panel(); s.cancel_drag(); s.held.clear(); s.settle_clock(); s.focused = false; s.pointer_focused = false; s.pointer_position = None; s.settle_clock();
                    if let Some(p) = s.pointer.take() { if p.version() >= 3 { p.release(); } }
                    if let Some(k) = s.keyboard.take() { if k.version() >= 3 { k.release(); } }
                    if let Some((_, seat)) = s.seat.take() { if seat.version() >= 5 { seat.release(); } }
                }
                if let Some(i) = s.outputs.iter().position(|o| o.name == name) {
                    let o = s.outputs.remove(i); if o.proxy.version() >= 3 { o.proxy.release(); } s.update_scale();
                }
            }, _ => {}
        }
    }
}
impl Dispatch<xdg_wm_base::XdgWmBase, ()> for State {
    fn event(_: &mut Self, wm: &xdg_wm_base::XdgWmBase, e: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) { if let xdg_wm_base::Event::Ping { serial } = e { wm.pong(serial); } }
}
impl Dispatch<xdg_toplevel::XdgToplevel, ()> for State {
    fn event(s: &mut Self, _: &xdg_toplevel::XdgToplevel, e: xdg_toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            xdg_toplevel::Event::Configure { width, height, states } => {
                if width > 0 { s.pending_size.0 = width as u32; } else { s.pending_size.0 = s.desired.0; }
                if height > 0 { s.pending_size.1 = height as u32; } else { s.pending_size.1 = s.desired.1; }
                s.pending_suspended = states.chunks_exact(4).any(|b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]) == 9);
            }
            xdg_toplevel::Event::Close => { s.cancel_panel(); s.running = false; }
            _ => {}
        }
    }
}
impl Dispatch<xdg_surface::XdgSurface, ()> for State {
    fn event(s: &mut Self, x: &xdg_surface::XdgSurface, e: xdg_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_surface::Event::Configure { serial } = e {
            x.ack_configure(serial);
            if s.desired != s.pending_size {
                s.cancel_panel(); s.cancel_drag(); s.desired = s.pending_size;
                let _ = s.panel.reflow(s.desired);
                s.resized = true; s.urgent = true;
            }
            if !s.suspended && s.pending_suspended { s.cancel_panel(); s.cancel_drag(); }
            s.settle_clock();
            if s.suspended && !s.pending_suspended { s.urgent = true; }
            s.suspended = s.pending_suspended; s.configured = true; s.dirty = true;
            s.settle_clock();
        }
    }
}
impl Dispatch<wl_surface::WlSurface, ()> for State {
    fn event(s: &mut Self, surface: &wl_surface::WlSurface, e: wl_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if s.surface.as_ref() != Some(surface) { return; }
        match e {
            wl_surface::Event::Enter { output } => { if let Some(o) = s.outputs.iter_mut().find(|o| o.proxy == output) { o.entered = true; } s.update_scale(); }
            wl_surface::Event::Leave { output } => { if let Some(o) = s.outputs.iter_mut().find(|o| o.proxy == output) { o.entered = false; } s.update_scale(); }
            wl_surface::Event::PreferredBufferScale { factor } if factor > 0 => { s.preferred_scale = Some(factor); s.update_scale(); }
            _ => {}
        }
    }
}
impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(s: &mut Self, output: &wl_output::WlOutput, e: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_output::Event::Scale { factor } = e { if factor > 0 { if let Some(o) = s.outputs.iter_mut().find(|o| &o.proxy == output) { o.scale = factor; } s.update_scale(); } }
    }
}
impl Dispatch<wl_callback::WlCallback, ()> for State {
    fn event(s: &mut Self, cb: &wl_callback::WlCallback, e: wl_callback::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if matches!(e, wl_callback::Event::Done { .. }) && s.callback.as_ref() == Some(cb) {
            s.callback = None; s.callback_urgent_used = false;
        }
    }
}
impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(s: &mut Self, seat: &wl_seat::WlSeat, e: wl_seat::Event, _: &(), _: &Connection, q: &QueueHandle<Self>) {
        if !s.seat.as_ref().is_some_and(|(_, current)| current == seat) { return; }
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(c) } = e {
            if c.contains(wl_seat::Capability::Keyboard) { if s.keyboard.is_none() { s.keyboard = Some(seat.get_keyboard(q, ())); } }
            else { s.cancel_panel(); s.cancel_drag(); s.held.clear(); s.settle_clock(); s.focused = false; s.settle_clock(); if let Some(k) = s.keyboard.take() { if k.version() >= 3 { k.release(); } } }
            if c.contains(wl_seat::Capability::Pointer) { if s.pointer.is_none() { s.pointer = Some(seat.get_pointer(q, ())); } }
            else { s.cancel_panel(); s.cancel_drag(); s.pointer_focused = false; s.pointer_position = None; if let Some(p) = s.pointer.take() { if p.version() >= 3 { p.release(); } } }
        }
    }
}
impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn event(s: &mut Self, pointer: &wl_pointer::WlPointer, e: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if s.pointer.as_ref() != Some(pointer) { return; }
        match e {
            wl_pointer::Event::Enter { surface, surface_x, surface_y, .. } => {
                if s.surface.as_ref() != Some(&surface) { s.cancel_panel(); s.cancel_drag(); }
                s.pointer_focused = s.surface.as_ref() == Some(&surface);
                s.pointer_position = if s.pointer_focused { Some((surface_x, surface_y)) } else { None };
            }
            wl_pointer::Event::Leave { surface, .. } => {
                if s.surface.as_ref() == Some(&surface) { s.cancel_panel(); s.cancel_drag(); s.pointer_focused = false; s.pointer_position = None; }
            }
            wl_pointer::Event::Motion { surface_x, surface_y, .. } if s.pointer_focused => {
                s.pointer_position = Some((surface_x, surface_y));
                if s.panel.is_dragging() {
                    if let Some(position) = s.position() {
                        let edit = s.panel.pointer_move(position, s.desired);
                        if s.panel.is_dragging() { s.apply_edit(edit); }
                        else { s.cancel_panel(); }
                    }
                } else if let Some(uv) = s.uv() {
                    if s.renderer.as_mut().is_some_and(|r| r.is_dragging() && r.drag_to(uv)) { s.dirty = true; }
                }
            }
            wl_pointer::Event::Button { button, state: WEnum::Value(state), .. } if s.running && s.pointer_focused && s.configured && !s.suspended => {
                match (button, state) {
                    (272, wl_pointer::ButtonState::Pressed) => {
                        // An active panel transaction consumes repeated downs even outside its bounds.
                        if s.panel.is_dragging() { return; }
                        if let (Some(position), Some(r)) = (s.position(), s.renderer.as_mut()) {
                            let values = r.panel_values(s.paused);
                            let (consumed, edit) = s.panel.pointer_down(position, s.desired, &values);
                            if s.panel.is_dragging() && edit.is_some() {
                                // The hit only starts panel capture; the renderer still has the pre-drag settings.
                                s.drag_snapshot = Some(r.settings_snapshot(s.paused));
                            }
                            s.apply_edit(edit);
                            if consumed { s.cancel_drag(); s.dirty = true; s.urgent = true; return; }
                        }
                        if let Some(uv) = s.uv() {
                            s.settle_clock();
                            let radius = 6.0 / s.desired.1 as f32;
                            if s.renderer.as_mut().is_some_and(|r| !r.is_dragging() && r.begin_drag(uv, radius)) { s.dirty = true; s.urgent = true; }
                            s.settle_clock();
                        }
                    }
                    (272, wl_pointer::ButtonState::Released) => {
                        if s.panel.is_dragging() {
                            if let Some(position) = s.position() {
                                let edit = s.panel.pointer_up(position, s.desired);
                                let committed = s.apply_edit(edit);
                                s.finish_panel_drag(committed);
                            } else { s.cancel_panel(); }
                            return;
                        }
                        s.settle_clock();
                        if let Some(r) = s.renderer.as_mut() { if r.is_dragging() { r.end_drag(true); s.dirty = true; } }
                        s.settle_clock();
                    }
                    (273, wl_pointer::ButtonState::Pressed) => { if s.panel.is_dragging() { s.cancel_panel(); } else { s.cancel_drag(); } }
                    _ => {}
                }
            }
            wl_pointer::Event::AxisSource { axis_source: WEnum::Value(source) } => s.axis.source = Some(source),
            wl_pointer::Event::AxisDiscrete { axis: WEnum::Value(wl_pointer::Axis::VerticalScroll), discrete } => {
                s.axis.discrete = Some(s.axis.discrete.unwrap_or(0).saturating_add(discrete));
            }
            wl_pointer::Event::AxisValue120 { axis: WEnum::Value(wl_pointer::Axis::VerticalScroll), value120 } => {
                s.axis.value120 = Some(s.axis.value120.unwrap_or(0).saturating_add(value120));
            }
            wl_pointer::Event::Axis { axis: WEnum::Value(wl_pointer::Axis::VerticalScroll), value, .. } => {
                *s.axis.pixels.get_or_insert(0.0) += value;
                if pointer.version() < 5 {
                    // Legacy pointers report axis immediately, with no source or frame.
                    s.axis.source = Some(wl_pointer::AxisSource::Wheel);
                    s.flush_axis();
                }
            }
            wl_pointer::Event::Frame => s.flush_axis(),
            _ => {}
        }
    }
}
impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(s: &mut Self, keyboard: &wl_keyboard::WlKeyboard, e: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if s.keyboard.as_ref() != Some(keyboard) { return; }
        match e {
            wl_keyboard::Event::Enter { surface, keys, .. } => {
                if s.surface.as_ref() != Some(&surface) { s.cancel_panel(); s.cancel_drag(); }
                s.held.clear();
                if s.surface.as_ref() == Some(&surface) {
                    for bytes in keys.chunks_exact(4) { s.held.insert(u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])); }
                }
                s.settle_clock(); s.focused = s.surface.as_ref() == Some(&surface); s.settle_clock(); if s.focused { s.dirty = true; s.urgent = true; }
            },
            wl_keyboard::Event::Leave { surface, .. } => { if s.surface.as_ref() == Some(&surface) { s.cancel_panel(); s.cancel_drag(); s.held.clear(); s.settle_clock(); s.focused = false; s.settle_clock(); } },
            wl_keyboard::Event::Key { key, state: WEnum::Value(wl_keyboard::KeyState::Pressed), .. } if s.focused => { if s.held.insert(key) { s.key(key); } },
            wl_keyboard::Event::Key { key, state: WEnum::Value(wl_keyboard::KeyState::Released), .. } => { s.held.remove(&key); },
            _ => {}
        }
    }
}
