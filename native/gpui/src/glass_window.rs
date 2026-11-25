//! GPUI owns the window, input/IME and presentation; raytrace supplies the material.
use std::{cell::RefCell, collections::BTreeMap, path::PathBuf, rc::Rc, sync::Arc, time::Instant};
use gpui::{prelude::*, canvas, div, px, rgb, size, App, Bounds, Context, DispatchPhase, Entity, FocusHandle, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render,
    ScrollEvent, Size, Window, WindowBounds, WindowOptions, WindowingModes};
use gpui_wgpu::{register_frame_underlay, DeviceErrorState, FramePhase, TextOutline, TitleGlow, UnderlayFrame, wgpu};
use raw_window_handle::HasWindowHandle;
use pion_raytrace_lab::{appearance::SettingsSnapshot, glass_surface::{ChatGlassSurface, GlassSurface}, ui_material::{UiEmission, UiLight, UiMaterialSnapshot}, panel::{Control, DrawCommand, Panel, PanelDraw, PanelEdit, PanelKey},
    preferences::Preferences, renderer::{RenderOptions, Renderer}};
use pion_ui::effects::motion::MotionClock;
#[path = "clipboard_attachment.rs"]
pub(crate) mod clipboard_attachment;
mod history_bottom_style;
pub(crate) mod project_picker;

use crate::{background_image::DecodedBackground, background_video::{VideoConfig, VideoFrame, VideoSource}, composer_view::{AttachmentControl, ComposerBounds, MainView}, controls::GlassButtonState, system::{file_picker::{self, LocalFilePicker, Picker}, ui_preferences::Store}};

use crate::{backend_chat::Selection, backend_interactions::{InlineReferenceRequest, InteractionPanel, InteractionRequest, WorkspaceAction, WorkspaceRequest},
    backend_workspace, composer_view::BackendPickedFiles, media_dialog::{MediaDialog, MediaDialogRequest}};
use crate::chat_view::{ChatFrameState, OverlayGlass};
use crate::sidebar::{NewDraftIntent, SidebarShared, SidebarState, SidebarView};
use crate::business_workbench::{BusinessScope, Destination};
use pion_native_dev::conversation_state::ConversationTarget;
use crate::topbar::{HeldTitle, TabId, TopbarShared, TopbarState, TopbarView, WindowControl};
use crate::{dock_host::DockHandle, dock_view, workspace_dock::Edge};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct RowTaskHistory {
    pub(crate) route: String,
    pub(crate) target: ConversationTarget,
    scope: BusinessScope,
}

type Graphics = Rc<RefCell<GraphicsState>>;
struct GraphicsState {
    renderer: Option<Renderer>,
    background: Option<DecodedBackground>,
    dot_settings: crate::dot_background::DotSettings,
    dot_active: bool,
    dot_mask: Option<crate::dot_background::DotMask>,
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
    chat_frame: ChatFrameState,
    divider_glass: dock_view::DividerGlass,
    dock_close_lights: dock_view::DockCloseLights,
    project_glass: OverlayGlass,
    media_glass: OverlayGlass,
    slash_glass: OverlayGlass,
    history_bottom_glass: OverlayGlass,
    selected_session_glass: OverlayGlass,
    session_menu_glass: OverlayGlass,
    composer_hidden: bool,
    page_animating: bool,
    status_animating: bool,
    static_wallpaper: bool,
    underlay: AcceptedUnderlay,
    layout_inputs: LayoutInputs,
    attachment: AttachmentControl,
    picker: Picker,
    sidebar: SidebarState,
    topbar: TopbarState,
    logical_size: (u32, u32),
    scale: f32,
    active: bool,
    paused: bool,
    closing: bool,
    finished: bool,
    reported_frame: bool,
    startup_probe: Option<Instant>,
    started: Instant,
    scroll_last: Option<Instant>,
    clock: MotionClock,
    preferences: Preferences,
    options: RenderOptions,
    panel: Panel,
    ui_store: Store,
    ui_store_ready: bool,
    ui_save_error: Option<String>,
    drag_snapshot: Option<SettingsSnapshot>,
}
#[derive(Default)]
struct LayoutInputs {
    size: Option<(u32, u32)>,
    slabs: Option<[Option<GlassSurface>; 3]>,
    control: Option<UiMaterialSnapshot>,
    chat: Option<LayoutGlass>,
    lights: Option<Vec<UiLight>>,
}

struct LayoutGlass {
    ordinary: Vec<ChatGlassSurface>,
    front: Vec<(ChatGlassSurface, f32)>,
}

impl LayoutGlass {
    #[cfg(test)]
    fn sync(previous: &mut Option<Self>, ordinary: impl Iterator<Item = ChatGlassSurface> + Clone,
        publish: impl FnOnce(&[ChatGlassSurface]) -> Result<bool, String>,
    ) -> Result<bool, String> {
        Self::sync_depth(previous, ordinary, std::iter::empty(), |ordinary, _| publish(ordinary))
    }

    fn sync_depth(previous: &mut Option<Self>, ordinary: impl Iterator<Item = ChatGlassSurface> + Clone,
        front: impl Iterator<Item = (ChatGlassSurface, f32)> + Clone,
        publish: impl FnOnce(&[ChatGlassSurface], &[(ChatGlassSurface, f32)]) -> Result<bool, String>,
    ) -> Result<bool, String> {
        if previous.as_ref().is_some_and(|old|
            ordinary.clone().eq(old.ordinary.iter().copied()) && front.clone().eq(old.front.iter().copied())) { return Ok(false); }
        let ordinary = ordinary.collect::<Vec<_>>();
        let front = front.collect::<Vec<_>>();
        let changed = publish(&ordinary, &front)?;
        *previous = Some(Self { ordinary, front });
        Ok(changed)
    }
}

// Exact, already resolved colour, before GPUI and F12. No optical history,
// reprojection, or sampling of a previously presented surface.
#[derive(Default)]
struct AcceptedUnderlay {
    texture: Option<wgpu::Texture>,
    accepted: bool,
    reported_reuse: bool,
}

impl AcceptedUnderlay {
    fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, target: &wgpu::Texture,
        view: &wgpu::TextureView, cacheable: bool, dirty: bool,
        render: impl FnOnce(&wgpu::Texture, &wgpu::TextureView) -> Result<(), String>,
    ) -> Result<bool, String> {
        // True only for a copy of previously resolved color, not a cache fill.
        // A static wallpaper says nothing about the lamps. Populate the cache
        // only on a repeat of accepted renderer inputs, after prepaint updates.
        // A dirty frame still resolves exactly once, straight into this target.
        if dirty {
            self.texture = None;
            self.accepted = false;
            return render(target, view).map(|()| false);
        }
        let extent = target.size();
        let format = target.format();
        // Limit retained swapchain-format colour to 32 MiB (including 4K RGBA8).
        let fits = format.block_copy_size(None).is_some_and(|bytes|
            u64::from(extent.width) * u64::from(extent.height) * u64::from(bytes) <= 32 * 1024 * 1024);
        if !cacheable || !fits || !target.usage().contains(wgpu::TextureUsages::COPY_DST) {
            *self = Self::default();
            return render(target, view).map(|()| false);
        }
        if self.texture.as_ref().is_none_or(|texture| texture.size() != extent || texture.format() != format) {
            self.accepted = false;
            self.texture = Some(device.create_texture(&wgpu::TextureDescriptor {
                label: Some("pion-accepted-wallpaper-underlay"), size: extent, format,
                mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            }));
        }
        let texture = self.texture.as_ref().expect("underlay allocated for this target");
        let reused = self.accepted;
        if !reused {
            self.accepted = false;
            render(texture, &texture.create_view(&Default::default()))?;
            self.accepted = true;
        }
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("pion-copy-accepted-underlay"),
        });
        encoder.copy_texture_to_texture(texture.as_image_copy(), target.as_image_copy(), extent);
        queue.submit(Some(encoder.finish()));
        if reused && !self.reported_reuse {
            eprintln!("[pion-native] reused resolved wallpaper underlay at {}x{}", extent.width, extent.height);
            self.reported_reuse = true;
        }
        Ok(reused)
    }
}

impl GraphicsState {
    fn apply_dot_background(&mut self, settings: &crate::dot_background::DotSettings,
        mask: Option<crate::dot_background::DotMask>,
    ) -> Result<(), String> {
        settings.validate()?;
        self.settle_clock();
        let animation = settings.animation.parse()?;
        if let Some(mask) = mask {
            if let Some(video) = &mut self.video { video.finish_blocking()?; }
            if let Some(renderer) = &mut self.renderer {
                renderer.set_dot_matrix_background(mask.width, mask.height, &mask.alpha, animation)?;
                renderer.set_dot_matrix_style(settings.style())?;
                self.dot_mask = None;
            } else {
                self.dot_mask = Some(mask);
            }
        } else if let Some(renderer) = &mut self.renderer {
            renderer.set_dot_matrix_style(settings.style())?;
            renderer.set_dot_matrix_animation(animation)?;
        }
        self.dot_active = true;
        self.video = None;
        self.pending_video = None;
        self.background = None;
        self.video_has_frame = false;
        self.dot_settings = settings.clone();
        self.static_wallpaper = settings.animation == "static";
        self.underlay = AcceptedUnderlay::default();
        self.ui_store.save_dot_background(settings)
            .map_err(|error| format!("背景已应用，保存失败：{error}"))
    }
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
        if edit.control == Control::Defaults && self.renderer.as_ref().is_some_and(|r| r.selected_target() == 0) { self.paused = false; }
        if let Some(renderer) = &mut self.renderer {
            if let Err(error) = renderer.apply_panel_edit(edit) { self.fail(error); }
        }
        self.settle_clock();
    }
    fn snapshot(&self) -> Option<SettingsSnapshot> {
        self.renderer.as_ref().map(|renderer| renderer.settings_snapshot(self.paused))
    }
    fn save_confirmed(&mut self) {
        if !self.ui_store_ready || self.error.is_some() { return; }
        if let Some(snapshot) = self.snapshot() {
            match self.ui_store.save(&snapshot) {
                Ok(()) => self.ui_save_error = None,
                Err(error) => { eprintln!("[pion-native] UI preferences save: {error}"); self.ui_save_error = Some(error); }
            }
        }
    }
    fn cancel_panel(&mut self) {
        let edit = self.panel.cancel_drag(); self.apply(edit);
        self.drag_snapshot = None;
        self.scroll_last = None;
    }
    fn fail(&mut self, error: String) {
        if self.error.is_none() { eprintln!("[pion-native] graphics stopped: {error}"); self.error = Some(error); }
    }
    fn advance_attachment(&mut self, window: &Window) {
        let picker = self.picker.borrow();
        self.attachment.borrow_mut().advance(window.is_visible() && !self.closing && !self.composer_hidden, self.active,
            picker.is_pending(), picker.is_busy() && !picker.is_pending(),
            self.preferences.reduced_motion, self.preferences.forced_colors);
    }
    fn window_changed(&mut self, window: &Window) {
        self.update_window(window);
        self.advance_attachment(window);
    }
    fn update_window(&mut self, window: &Window) {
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
    fn draw(&mut self, mut frame: UnderlayFrame<'_>) -> Result<(), String> {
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
            let build = self.startup_probe.map(|_| Instant::now());
            let renderer = pollster::block_on(Renderer::new_shared(&frame.context.adapter,
                (*frame.context.device).clone(), (*frame.context.queue).clone(), frame.size.0, frame.size.1,
                frame.format, self.options, false))?;
            if let (Some(start), Some(build)) = (self.startup_probe, build) {
                let done = Instant::now();
                let adapter = frame.context.adapter.get_info();
                eprintln!("[pion-startup] stage=new_shared init_ms={:.3} duration_ms={:.3} includes=pipelines,resources,validation backend={:?} device={:?} adapter={:?}",
                    ms(build - start), ms(done - build), adapter.backend, adapter.device_type, adapter.name);
            }
            self.renderer = Some(renderer); self.format = Some(frame.format);
            if let Some(snapshot) = self.ui_store.load() {
                match self.renderer.as_mut().expect("initialized material renderer").restore_settings(&snapshot) {
                    Ok(()) => {
                        self.paused = snapshot.globals.iter().find(|edit| edit.control == Control::Paused).is_some_and(|edit| edit.value > 0.5);
                        self.ui_store_ready = true;
                    }
                    Err(error) => { eprintln!("[pion-native] UI preferences restore: {error}"); self.ui_save_error = Some(format!("restore: {error}")); },
                }
            }
            if let Some(background) = &self.background {
                self.renderer.as_mut().expect("initialized material renderer")
                    .set_image_background(background.width, background.height, &background.rgba)?;
            }
            self.background = None;
            if let Some(mask) = self.dot_mask.take() {
                self.renderer.as_mut().expect("initialized material renderer")
                    .set_dot_matrix_background(mask.width, mask.height, &mask.alpha, self.dot_settings.animation.parse()?)?;
                self.renderer.as_mut().expect("initialized material renderer").set_dot_matrix_style(self.dot_settings.style())?;
            }
        }
        if frame.phase == FramePhase::Underlay || !self.static_wallpaper { self.settle_clock(); }
        if let Some(error) = &self.error { return Err(error.clone()); }
        let moving = self.moving();
        let renderer = self.renderer.as_mut().expect("initialized material renderer");
        if frame.phase == FramePhase::Underlay {
            let held_title = if self.active && !self.closing && !self.panel.is_open() {
                self.topbar.borrow().held_title
            } else { None };
            *frame.text_outline = native_text_outline(self.scale, self.preferences.forced_colors, held_title);
            let inputs = &mut self.layout_inputs;
            if inputs.size != Some(frame.size) {
                renderer.resize(frame.size.0, frame.size.1)?;
                // Renderer clears transient glass descriptors on resize, even if logical bounds match.
                *inputs = LayoutInputs { size: Some(frame.size), ..Default::default() };
            }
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
            if self.video.is_none() || self.video_has_frame {
                let measured = self.bounds.borrow().filter(|m| !self.composer_hidden && m.bounds.size.width > px(0.) && m.bounds.size.height > px(0.));
                let composer = measured.map(|m| GlassSurface {
                    x: m.bounds.origin.x.into(), y: m.bounds.origin.y.into(),
                    width: m.bounds.size.width.into(), height: m.bounds.size.height.into(),
                    viewport_width: viewport[0], viewport_height: viewport[1], corner_radius: m.corner_radius,
                });
                let control = self.attachment.borrow();
                let ui_material = measured.and(control.geometry).map_or(UiMaterialSnapshot::default(), |geometry| {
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
                            power: control.emission_power(self.preferences.forced_colors),
                        }),
                    }
                });
                if inputs.control != Some(ui_material) {
                    renderer.set_ui_materials(ui_material)?;
                    inputs.control = Some(ui_material);
                }
                let sidebar = self.sidebar.borrow();
                let topbar = self.topbar.borrow();
                let normalize = |surface: GlassSurface| GlassSurface { viewport_width: viewport[0], viewport_height: viewport[1], ..surface };
                let slabs = [composer, sidebar.glass.map(normalize), topbar.glass.map(normalize)];
                if inputs.slabs != Some(slabs) {
                    renderer.set_composer_visible(composer.is_some());
                    if let Some(surface) = composer { renderer.set_glass_surface(surface)?; }
                    renderer.set_glass_panels(slabs[1], slabs[2])?;
                    inputs.slabs = Some(slabs);
                }
                // Compare the complete ordered, normalized prepaint snapshots in place.
                // The first empty snapshot still retires any default renderer inputs.
                let chat = self.chat_frame.borrow();
                let dividers = self.divider_glass.get();
                let overlays = [self.slash_glass.get(), self.project_glass.get(), self.media_glass.get()];
                // The optional button face yields to the existing 64 layout slots.
                // Front slabs have explicit physical depth, independent of paint order.
                let front = [(self.selected_session_glass.get(), 0.36), (self.session_menu_glass.get(), 0.62)];
                let front_count = front.iter().filter(|(surface, _)| surface.is_some()).count();
                let occupied = chat.glass.len() + dividers.iter().flatten().count()
                    + overlays.iter().flatten().count() + front_count;
                let bottom = self.history_bottom_glass.get().filter(|_| occupied < 64);
                let normalize_patch = |p: ChatGlassSurface| ChatGlassSurface { surface: normalize(p.surface), ..p };
                // Ordinary patches keep their complete normalized paint order.
                LayoutGlass::sync_depth(&mut inputs.chat, chat.glass.iter().chain(dividers.iter().flatten())
                    .chain(bottom.iter()).chain(overlays.iter().flatten()).take(64 - front_count).copied().map(normalize_patch),
                    front.into_iter().filter_map(|(surface, z)| surface.map(|surface| (normalize_patch(surface), z))),
                    |patches, front| renderer.set_depth_layout_glass(patches, front))?;
                // One ordered replacement per viewport, from all admitted hosts.
                let close = self.dock_close_lights.get();
                let lamps_changed = sync_layout_list(&mut inputs.lights, sidebar.lights.iter().chain(&topbar.lights)
                    .chain(&chat.status_lights).chain(close.iter().flatten()).map(|light| UiLight { viewport, ..*light }),
                    |lights| renderer.set_ui_lights(lights))?;
                let forced = self.preferences.forced_colors;
                // Query dirty state after all producer updates. Renderer owns optical,
                // display, and capture invalidation; a moving lamp is still dirty.
                let dirty = renderer.needs_frame(moving);
                let cacheable = !dirty && self.static_wallpaper && self.status_animating && !forced
                    && !self.page_animating && !sidebar.animating && !topbar.animating
                    && !control.needs_frame() && !self.panel.is_open()
                    && frame.target.format().block_copy_size(None).is_some_and(|stride|
                        renderer.admits_host_frame_image(u64::from(frame.size.0) * u64::from(frame.size.1) * u64::from(stride)));
                let reused = self.underlay.draw(&frame.context.device, &frame.context.queue, frame.target,
                    frame.view, cacheable, dirty, |target, view|
                        renderer.render_into(moving, &PanelDraw::default(), self.scale, forced, target, view))?;
                if let Some(profile) = frame.profile() {
                    if reused {
                        profile.copied_cached();
                    } else {
                        profile.rendered(renderer.last_accepted_optics_dispatch());
                    }
                    if !forced {
                        // A status tick can reuse a prepaint snapshot. Count
                        // eligible lamp snapshots and actual admissions separately.
                        profile.sampled_lamps(lamps_changed, self.status_animating && !chat.status_lights.is_empty());
                    }
                }
            } else {
                // The video owns the background; show black until its first actual frame.
                let mut encoder = frame.context.device.create_command_encoder(&Default::default());
                { let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: frame.view, depth_slice: None,
                        resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                    ..Default::default()
                }); }
                frame.context.queue.submit(Some(encoder.finish()));
            }
            if let Some(start) = self.startup_probe.filter(|_| !self.reported_frame) {
                eprintln!("[pion-startup] stage=glass_submit_return elapsed_ms={:.3}", ms(start.elapsed()));
            }
        } else {
            if self.panel.is_open() {
                let values = renderer.panel_values(self.paused);
                let mut panel = self.panel.draw(self.logical_size, &values, self.preferences.forced_colors);
                let status = if self.ui_store.error().is_some() { Some("设置读取失败，保存已停用") }
                    else if self.ui_store.disabled() { Some("设置保存未启用") }
                    else if self.ui_save_error.is_some() { Some("设置保存失败，后续修改可重试") }
                    else { None };
                if let Some(DrawCommand::Text { text, .. }) = panel.commands.iter_mut().find(|command| matches!(command, DrawCommand::Text { text, .. } if text.starts_with("Delete 恢复继承"))) {
                    *text = status.unwrap_or("Delete 恢复继承").into();
                }
                renderer.render_overlay(frame.view, &panel, self.scale)?;
            }
            if !self.reported_frame {
                self.reported_frame = true;
                eprintln!("[pion-native] shared glass/GPUI frame submitted at {}x{}; business backend disabled", frame.size.0, frame.size.1);
            }
        }
        Ok(())
    }
    fn needs_non_status_frame(&self) -> bool {
        !self.closing && !self.preferences.forced_colors && self.error.is_none()
            && (self.page_animating || self.topbar.borrow().animating || self.sidebar.borrow().animating || self.panel.motion_animating() || self.attachment.borrow().needs_frame() || self.pending_video.is_some() || self.moving() || ((self.video.is_none() || self.video_has_frame) && self.renderer.as_ref().is_some_and(|r| r.needs_frame(false))))
    }
    /// Synchronous barrier: an unknown completion retains this call stack, App and native window.
    fn finish(&mut self) {
        if self.finished { return; }
        self.cancel_panel();
        self.closing = true;
        if let Err(error) = self.ui_store.finish() { retain_unknown(&error); }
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
        // Drop our shared GPU handles while GPUI still owns the Wayland display.
        self.underlay.texture.take();
        self.renderer.take();
        self.gpu_device.take();
        self.finished = true;
    }
}

fn native_text_outline(scale: f32, forced_colors: bool, held_title: Option<HeldTitle>) -> Option<TextOutline> {
    // The title effect is confined to the foreground glyph pass. It never
    // becomes a light in the glass renderer or dirties its layout inputs.
    (!forced_colors).then(|| TextOutline {
        radius: scale,
        title_glow: held_title.map(|title| {
            let rim = gpui::rgb(pion_raytrace_lab::ui_material::UI_BLUE_SRGB);
            TitleGlow { bounds: title.bounds.map(|edge| edge * scale), strength: title.strength,
                color: [rim.r, rim.g, rim.b] }
        }),
    })
}

fn retain_unknown(error: &str) -> ! {
    eprintln!("[pion-native] {error}; retaining PID {} and its GPUI/GPU resources", std::process::id());
    loop { std::thread::park(); }
}

const WORKSPACE_KEYS: &str = "PionGlassWorkspace";
const TAB_KEYS: &str = "PionGlassTabKeys";

fn workspace_tab_bindings() -> Vec<gpui::KeyBinding> {
    ["tab", "shift-tab", "ctrl-tab"].into_iter().flat_map(|key| {
        // GPUI resolves keymap actions before raw capture. Reserve the
        // workspace chords here, including at Input's deeper context.
        [TAB_KEYS, "PionGlassTabKeys > Input"].map(|context| {
            gpui::KeyBinding::new(key, gpui::NoAction, Some(context))
        })
    }).chain(std::iter::once(gpui::KeyBinding::new(
        "ctrl-tab", gpui::NoAction, Some("PionProjectSearch > Input"),
    ))).chain(["up", "down", "enter", "tab", "escape"].into_iter().map(|key| {
        // The measured command popup adds this ancestor only to a live editor.
        gpui::KeyBinding::new(key, gpui::NoAction, Some("PionSlashActive > Input"))
    })).collect()
}

fn is_chat_mode_chord(stroke: &gpui::Keystroke) -> bool {
    let mods = stroke.modifiers;
    stroke.key == "tab" && mods.control && !mods.shift && !mods.alt && !mods.platform && !mods.function
}

fn is_chat_mode_press(event: &KeyDownEvent) -> bool {
    !event.is_held && !event.prefer_character_input && is_chat_mode_chord(&event.keystroke)
}

fn init_workspace_keys(cx: &mut App) {
    cx.bind_keys(workspace_tab_bindings());
    // GPUI's no-focus dispatch starts above the workspace. Bridge that
    // case, plus F12 from an outer overlay, only for this window root type.
    cx.intercept_keystrokes(|event, window, cx| {
        // This legacy bridge has no repeat bit. Never admit a mode switch here.
        if is_chat_mode_chord(&event.keystroke) { return; }
        let outside = !event.context_stack.iter().any(|context| context.contains(WORKSPACE_KEYS));
        if !outside || (window.focused(cx).is_some() && event.keystroke.key != "f12") { return; }
        if let Some(root) = RootView::for_window(window, cx) {
            let event = KeyDownEvent {
                keystroke: event.keystroke.clone(), is_held: false,
                prefer_character_input: event.input_preference == gpui::InputPreference::CharacterInput,
            };
            root.update(cx, |root, cx| root.key(&event, window, cx));
        }
    }).detach();
}

pub(super) struct RootView {
    terminal: Entity<crate::terminal_pane::TerminalPane>,
    content: Entity<MainView>,
    sidebar: Entity<SidebarView>,
    topbar: Entity<TopbarView>,
    dock: DockHandle,
    graphics: Graphics,
    panel_focus: FocusHandle,
    divider_focus: BTreeMap<u8, FocusHandle>,
    divider_grab: Option<DividerGrab>,
    close_press: Option<(TabId, u64, Point<Pixels>)>,
    settings_open: bool,
    context_page: Option<Destination>,
    slash_auth_provider: Option<Option<String>>,
    context_scope: Option<crate::business_wire::BusinessScope>,
    project_modal: Option<project_picker::ProjectModal>,
    history_bottom_hover: Option<((u64, u64), pion_ui::animation::ScalarTransition)>,
    backend: Option<backend_workspace::Workspace>,
    system_close_notice: Option<&'static str>,
    #[cfg(target_os = "linux")]
    clipboard_read: Option<gpui::Task<()>>,
    media_dialog: Option<Entity<MediaDialog<Selection>>>,
}

struct DividerGrab {
    focus: FocusHandle,
    viewport: Size<Pixels>,
    scale: f32,
}
impl DividerGrab {
    fn current(&self, window: &Window) -> bool {
        self.focus.is_focused(window) && self.viewport == window.viewport_size()
            && self.scale == window.scale_factor()
    }
}

fn position(p: Point<gpui::Pixels>) -> [f32; 2] { [p.x.into(), p.y.into()] }
impl RootView {
    pub(super) fn terminal_pane(&self) -> Entity<crate::terminal_pane::TerminalPane> { self.terminal.clone() }
    fn for_window(window: &Window, cx: &App) -> Option<Entity<Self>> {
        window.root::<gpui_base::Root>()??.read(cx).view().clone().downcast().ok()
    }

    // Recheck on release/motion and non-pointer Button activation. An unowned
    // topbar (or one replaced in this window) has no admission authority.
    pub(super) fn topbar_blocked(owner: &Entity<TopbarView>, window: &mut Window, cx: &mut App, admit: bool) -> bool {
        let Some(root) = Self::for_window(window, cx) else { return true; };
        root.update(cx, |root, cx| {
            root.topbar != *owner || root.graphics.borrow().panel.is_open()
                || root.tab_input_blocked(window, cx, admit)
        })
    }

    fn window_control_allowed(&self, window: &Window, cx: &App) -> bool {
        if self.backend.is_none() || !window.is_window_active() || !window.is_visible() { return false; }
        {
            let graphics = self.graphics.borrow();
            let picker = graphics.picker.borrow();
            if graphics.closing || graphics.panel.is_open() || picker.is_busy() || picker.closing() { return false; }
        }
        !self.dock.resizing() && !cx.has_active_drag() && self.project_modal.is_none()
            && !self.sidebar.read(cx).project_dialog_open()
            && !self.media_dialog_open(cx) && !self.workbench_child_open(cx)
            && gpui_base::active_focus_trap(window, cx).is_none()
    }

    pub(super) fn topbar_window_control_allowed(owner: &Entity<TopbarView>, window: &Window, cx: &App) -> bool {
        Self::for_window(window, cx).is_some_and(|root| {
            let root = root.read(cx);
            root.topbar == *owner && root.context_page.is_none() && root.window_control_allowed(window, cx)
        })
    }

    // Sidebar listeners already hold their own entity. Consult only the
    // workspace and editor owners to avoid reentering the calling sidebar.
    pub(super) fn project_action_blocked(owner:&Entity<SidebarView>, window:&mut Window, cx:&mut App, admit:bool) -> bool {
        let Some(root)=Self::for_window(window,cx) else { return true; };
        root.update(cx, |root,cx| root.sidebar!=*owner || root.settings_open || root.context_page.is_some() || root.project_modal.is_some() || root.graphics.borrow().closing
            || root.graphics.borrow().panel.is_open() || root.dock.resizing() || cx.has_active_drag()
            || !window.is_visible() || !window.is_window_active() || gpui_base::active_focus_trap(window,cx).is_some()
            || root.content.update(cx,|view,cx| view.navigation_blocked(window,cx,admit)))
    }

    pub(crate) fn selected_session_glass(owner: &Entity<SidebarView>, window: &Window, cx: &App) -> Option<OverlayGlass> {
        let root = Self::for_window(window, cx)?;
        let root = root.read(cx);
        (root.sidebar == *owner).then(|| root.graphics.borrow().selected_session_glass.clone())
    }

    /// Reads only the adopted catalog and workbench scope. Sidebar input owns
    /// its entity during this call, so do not reenter the sidebar here.
    pub(crate) fn row_task_history(owner: &Entity<SidebarView>, window: &Window, cx: &App, cwd: &str, route: &str) -> Option<RowTaskHistory> {
        let root = Self::for_window(window, cx)?;
        let root = root.read(cx);
        if root.sidebar != *owner || !root.chat_pane_visible(window) || root.context_page.is_some() { return None; }
        root.resolve_row_task_history(cwd, route).map(|(source, _, _)| source)
    }

    fn resolve_row_task_history(&self, cwd: &str, route: &str) -> Option<(RowTaskHistory, Entity<crate::business_workbench::BusinessWorkbench>, String)> {
        let backend = self.backend.as_ref()?;
        let scope = backend.workbench_scope(true);
        if !scope.active { return None; }
        let (view, target, title) = backend.sidebar_task_history(cwd, route)?;
        Some((RowTaskHistory { route: route.to_owned(), target, scope }, view, title))
    }

    fn owns_tab_keys(&self, window: &Window, cx: &App) -> bool {
        if self.settings_open || self.context_page.is_some() || self.project_modal.is_some() || self.sidebar.read(cx).project_dialog_open() || self.media_dialog_open(cx)
            || gpui_base::active_focus_trap(window, cx).is_some() { return false; }
        // The editor is focused during construction. GPUI's context_stack()
        // indexes the last *rendered* dispatch tree; the first layout has none.
        if !self.graphics.borrow().reported_frame {
            return window.focused(cx).is_none() || self.content.read(cx).owns_text_focus(window, cx);
        }
        if window.focused(cx).is_none() { return true; }
        let contexts = window.context_stack();
        contexts.iter().any(|context| context.contains(WORKSPACE_KEYS))
            && (!contexts.iter().any(|context| context.contains("Input"))
                || self.content.read(cx).owns_text_focus(window, cx))
    }

    fn tab_input_blocked(&mut self, window: &mut Window, cx: &mut Context<Self>, admit: bool) -> bool {
        self.graphics.borrow().closing || self.settings_open || self.context_page.is_some() || !window.is_visible() || !window.is_window_active()
            || self.sidebar.read(cx).project_dialog_open() || cx.has_active_drag() || gpui_base::active_focus_trap(window, cx).is_some()
            || (!self.dock.profile() && !self.owns_tab_keys(window, cx) && !self.sidebar.read(cx).project_input_focused(window, cx))
            || (self.dock.profile() && (self.project_modal.is_some() || self.media_dialog_open(cx)
                || self.workbench_child_open(cx)))
            || self.sidebar.update(cx, |v,cx| v.project_composing(window,cx,admit))
            || self.content.update(cx, |v,cx| v.navigation_blocked(window,cx,admit))
    }

    fn pane_visible_under_context(&self, tab: TabId, window: &Window) -> bool {
        window.is_visible() && !self.settings_open && !self.graphics.borrow().closing
            && self.dock.pane_visible(tab)
    }

    fn chat_pane_visible(&self, window: &Window) -> bool {
        // Context pages still use the underlying Chat selection lease.
        self.pane_visible_under_context(TabId::Chat, window)
    }

    fn dock_page_exposed(&self, tab: TabId, window: &Window) -> bool {
        self.context_page.is_none() && self.pane_visible_under_context(tab, window)
    }

    fn backend_visible(&self, window: &Window, cx: &App) -> bool {
        self.chat_pane_visible(window) && !self.sidebar.read(cx).bot_target()
    }

    fn open_new_draft(&mut self, intent: &NewDraftIntent, window: &mut Window, cx: &mut Context<Self>) {
        if self.graphics.borrow().panel.is_open() || self.dock.resizing()
            || self.tab_input_blocked(window, cx, false)
            || self.sidebar.read(cx).bot_target()
            || self.sidebar.read(cx).active_session().as_deref() != Some(intent.route.as_str())
            || !self.backend.as_ref().is_some_and(|backend| backend.project_cwd() == intent.cwd.as_str())
        { return; }
        self.topbar.update(cx, |view, cx| view.select(TabId::Chat, window, cx));
        let visible = self.backend_visible(window, cx);
        if let Some(backend) = &mut self.backend && visible {
            // Adopt in the input event turn, before paint or owner polling can
            // reconcile the sidebar with startup/list selection. /new has
            // finished its original-editor cleanup by the time this event runs.
            backend.set_active(true, cx);
            backend.select_new_draft(&intent.route, cx);
            sync_chat_page(&self.content, &self.sidebar, &self.dock, window, cx);
            cx.notify();
        }
    }

    // Keep the selection lease for scoped Settings and visible Git panes;
    // Chat input still follows backend_visible.
    fn backend_owner_visible(&self, window: &Window, cx: &App) -> bool {
        window.is_visible() && !self.graphics.borrow().closing && !self.sidebar.read(cx).bot_target()
            && (self.chat_pane_visible(window) || self.settings_open
                || self.dock_page_exposed(TabId::Review, window) || self.dock_page_exposed(TabId::GitTree, window))
    }

    fn workbench_overlay_clear(&self, window: &Window, cx: &App) -> bool {
        window.is_visible() && window.is_window_active() && !self.dock.resizing() && self.project_modal.is_none()
            && !cx.has_active_drag() && !self.sidebar.read(cx).project_dialog_open() && !self.media_dialog_open(cx)
            && gpui_base::active_focus_trap(window, cx).is_none() && {
                let g = self.graphics.borrow();
                let picker = g.picker.borrow();
                !g.closing && !g.panel.is_open() && !picker.is_busy() && !picker.closing() && !g.sidebar.borrow().request_chat
            }
    }

    fn settings_destination(&self) -> Option<Destination> {
        self.settings_open.then(|| self.graphics.borrow().sidebar.borrow().section)
            .and_then(crate::sidebar::section_destination)
    }

    pub(super) fn workbench_input_allowed(&self, window: &Window, cx: &App) -> bool {
        (self.settings_destination().is_some() || self.context_page.is_some() && self.backend_visible(window, cx)
            && self.backend.as_ref().is_some_and(|backend| backend.workbench_scope_matches(self.context_scope.as_ref(), true)))
            && self.workbench_overlay_clear(window, cx)
    }

    fn workbench_child_open(&self, cx: &App) -> bool {
        self.backend.as_ref().and_then(|backend| backend.workbench())
            .is_some_and(|view| view.read(cx).child_surface_open(cx))
    }

    fn dock_git_allowed(&self, window: &Window, cx: &App) -> bool {
        (self.dock_page_exposed(TabId::Review, window) || self.dock_page_exposed(TabId::GitTree, window))
            && !self.sidebar.read(cx).bot_target() && self.workbench_overlay_clear(window, cx)
    }

    fn sync_terminal_surface(&self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        let exposed = self.dock_page_exposed(TabId::Terminal, window);
        if !exposed && window.focused(cx).is_some()
            && window.context_stack().iter().any(|c| c.contains(dock_view::TERMINAL_PANE_KEYS))
        {
            window.blur(cx);
        }
        // Retire input and geometry only; the terminal owner keeps polling
        // the same entity and holds any existing PTY until actual exit.
        let forced = self.graphics.borrow().preferences.forced_colors;
        self.terminal.update(cx, |pane, cx| pane.set_surface(exposed, enabled, forced, cx));
    }

    fn clone_drawer_allowed(&self, window: &Window, cx: &App) -> bool {
        !self.settings_open && self.backend_input_allowed(window, cx) && self.workbench_overlay_clear(window, cx)
            && !self.workbench_child_open(cx)
    }

    fn sync_workbench(&mut self, window: &Window, cx: &mut App) {
        if self.context_page.is_some() && self.backend.as_ref().is_none_or(|backend| {
            !backend.workbench_scope_matches(self.context_scope.as_ref(), true)
        }) {
            self.context_page = None;
            self.context_scope = None;
        }
        let clone = self.clone_drawer_allowed(window, cx)
            && self.backend.as_ref().is_some_and(|backend| backend.clone_drawer_current(cx));
        let allowed = clone || self.workbench_input_allowed(window, cx) || self.dock_git_allowed(window, cx);
        let destination = self.context_page.or_else(|| self.settings_destination())
            .or(clone.then_some(Destination::Clone));
        let review = self.dock_page_exposed(TabId::Review, window);
        let history = self.dock_page_exposed(TabId::GitTree, window);
        let dock = (review || history).then_some((review, history));
        if let Some(backend) = &mut self.backend {
            if !clone { backend.retire_clone_drawer(cx); }
            backend.set_workbench_destination(destination, cx);
            if let Some(view) = backend.workbench() { view.update(cx, |view, cx| view.set_dock_git(dock, cx)); }
            backend.sync_workbench(allowed, cx);
        }
    }

    fn set_context_page(&mut self, page: Option<Destination>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if page == self.context_page || !self.workbench_overlay_clear(window, cx) || self.workbench_child_open(cx)
            || (page.is_some() && (self.context_page.is_some() || !self.backend_visible(window, cx)
                || self.backend.as_ref().is_none_or(|b| b.workbench().is_none() || !b.workbench_scope(true).active)
                || self.sidebar.update(cx, |view, cx| view.project_composing(window, cx, true))
                || !self.content.update(cx, |view, cx| view.can_open_settings(window, cx))))
        { return false; }
        self.context_page = page;
        self.context_scope = page.and_then(|_| self.backend.as_ref().map(|b| b.workbench_scope(true)));
        window.focus(&self.panel_focus, cx);
        self.sync_workbench(window, cx);
        if page.is_some() && let Some(view) = self.backend.as_ref().and_then(|backend| backend.workbench()) {
            view.update(cx, |view, cx| view.focus_page(window, cx));
        }
        self.sync_inline_references(false, window, cx);
        let auth_visible = self.auth_surface_visible(window, cx);
        if let Some(backend) = &mut self.backend { backend.set_auth_surface(auth_visible, cx); }
        cx.notify();
        true
    }

    fn open_sidebar_organizer(&mut self, intent: &crate::sidebar::organizer::OrganizerIntent, window: &mut Window, cx: &mut Context<Self>) {
        use crate::sidebar::organizer::OrganizerPage;
        let Some(view) = self.backend.as_ref().filter(|backend| backend.admits_sidebar_organizer(intent))
            .and_then(|backend| backend.workbench()).cloned() else { return; };
        if !self.set_context_page(Some(Destination::Organizer), window, cx) { return; }
        view.update(cx, |view, cx| match (intent.page, intent.path.as_deref()) {
            (OrganizerPage::Archive, None) => view.open_archive(cx),
            (OrganizerPage::NewFolder, None) => view.focus_folder_name(window, cx),
            (OrganizerPage::SelectedSession, Some(path)) => view.select_organizer_session(path, cx),
            _ => {},
        });
    }

    fn take_command_pane(&mut self, allowed: bool, window: &mut Window, cx: &mut Context<Self>) {
        use crate::backend_commands::CommandPane;
        let Some(pane) = self.backend.as_mut().and_then(|backend| backend.take_command_pane(allowed, &self.content, window, cx)) else { return; };
        if !allowed || !self.workbench_overlay_clear(window, cx) || self.context_page.is_some() { return; }
        match pane {
            CommandPane::Settings | CommandPane::Usage => {
                let page = if matches!(pane, CommandPane::Settings) { Destination::Capabilities } else { Destination::Usage };
                let sidebar = self.graphics.borrow().sidebar.clone();
                let mut sidebar = sidebar.borrow_mut();
                sidebar.settings_request = Some(true);
                sidebar.settings_section_request = Some(crate::sidebar::destination_section(page));
                window.refresh();
            }
            CommandPane::Trust => {
                // The existing chat panel owns trust display and approval.
                if let Some(backend) = &mut self.backend { backend.open_slash_trust(); }
            }
            CommandPane::Auth { provider } => {
                self.slash_auth_provider = Some(provider);
                let sidebar = self.graphics.borrow().sidebar.clone();
                let mut sidebar = sidebar.borrow_mut();
                sidebar.settings_request = Some(true);
                sidebar.settings_section_request = Some(crate::sidebar::destination_section(Destination::Providers));
                window.refresh();
            }
        }
        cx.notify();
    }

    fn auth_surface_visible(&self, window: &Window, cx: &App) -> bool {
        self.context_page.is_none() && self.settings_destination() == Some(Destination::Providers)
            && self.workbench_overlay_clear(window, cx)
    }

    fn media_dialog_open(&self, cx: &App) -> bool {
        self.media_dialog.as_ref().is_some_and(|dialog| dialog.read(cx).is_open())
    }

    fn backend_media_visible(&self, window: &Window, cx: &App) -> bool {
        self.context_page.is_none() && self.backend_visible(window, cx) && !self.graphics.borrow().panel.is_open()
            && !self.dock.resizing() && !cx.has_active_drag() && !self.sidebar.read(cx).project_dialog_open()
            && !self.graphics.borrow().sidebar.borrow().request_chat
    }

    fn resume_drawer_allowed(&self, window: &Window, cx: &App) -> bool {
        self.backend_input_allowed(window, cx) && {
            let g = self.graphics.borrow();
            let picker = g.picker.borrow();
            let sidebar = g.sidebar.borrow();
            !g.closing && !picker.is_busy() && !picker.closing()
                && sidebar.settings_request.is_none() && sidebar.pending_jump.is_none()
        }
    }

    fn clipboard_surface_visible(&self, window: &Window, cx: &App) -> bool {
        self.backend_media_visible(window, cx) && !self.media_dialog_open(cx)
            && gpui_base::active_focus_trap(window, cx).is_none() && {
                let graphics = self.graphics.borrow();
                let picker = graphics.picker.borrow();
                !graphics.closing && !picker.is_busy() && !picker.closing()
            }
    }

    fn backend_input_allowed(&self, window: &Window, cx: &App) -> bool {
        self.project_modal.is_none() && self.backend_media_visible(window, cx) && window.is_window_active() && !self.media_dialog_open(cx)
            && gpui_base::active_focus_trap(window, cx).is_none()
    }

    fn inline_references_allowed(&self, window: &Window, cx: &App) -> bool {
        self.backend_input_allowed(window, cx) && {
            let graphics = self.graphics.borrow();
            let picker = graphics.picker.borrow();
            !picker.is_busy() && !picker.closing()
        }
    }

    fn history_bottom_allowed(&self, window: &Window, cx: &App) -> bool {
        self.inline_references_allowed(window, cx) && !self.workbench_child_open(cx)
    }

    fn history_bottom_control(&mut self, window: &mut Window, cx: &mut App,
        root: gpui::WeakEntity<Self>, palette: crate::theme::NativePalette,
    ) -> Option<gpui::AnyElement> {
        self.graphics.borrow().history_bottom_glass.set(None);
        if !self.history_bottom_allowed(window, cx) {
            self.history_bottom_hover = None;
            if let Some(backend) = &mut self.backend { backend.retire_history_bottom(false, &self.content, cx); }
            return None;
        }
        let Some(offer) = self.backend.as_ref().and_then(|b| b.history_bottom_offer(self.content.read(cx))) else {
            self.history_bottom_hover = None;
            return None;
        };
        let clip = offer.clip();
        let graphics = self.graphics.borrow();
        // The transcript ends above the interaction stack and the actual flexed
        // composer. Use that measured edge; a floating slash panel can cut into it.
        let mut floor = clip.bottom();
        if let Some(composer) = *graphics.bounds.borrow() { floor = floor.min(composer.bounds.top()); }
        let width = px(history_bottom_style::DIAMETER);
        let height = width;
        let gap = px(8.);
        let right = clip.right() - px(16.); // leave the existing scrollbar exposed
        let left = right - width;
        if let Some(slash) = graphics.slash_glass.get() {
            let [x, y, r, b] = slash.clip;
            let top = px(y.max(slash.surface.y));
            if left < px(r.min(slash.surface.x + slash.surface.width)) && right > px(x.max(slash.surface.x))
                && floor - gap - height < px(b.min(slash.surface.y + slash.surface.height)) && floor > top
            {
                floor = top;
            }
        }
        let now = graphics.started.elapsed().as_secs_f64();
        let forced = graphics.preferences.forced_colors;
        let immediate = graphics.preferences.reduced_motion || forced;
        let glass = graphics.history_bottom_glass.clone();
        drop(graphics);
        let top = floor - gap - height;
        if left < clip.left() + gap || top < clip.top() + gap {
            self.history_bottom_hover = None;
            return None;
        }
        let scope = (offer.selection, offer.sample.gesture.scope);
        let hover_owner = root.clone();
        let hover = if offer.disabled || immediate {
            self.history_bottom_hover = None;
            0.
        } else {
            if self.history_bottom_hover.as_ref().is_none_or(|(owner, _)| *owner != scope) {
                self.history_bottom_hover = Some((scope, Default::default()));
            }
            let (_, fade) = self.history_bottom_hover.as_mut()?;
            if fade.active(now) { window.request_animation_frame(); }
            fade.sample(now)
        };
        let mut button = history_bottom_style::button(("return-to-history-bottom", offer.selection),
            palette, offer.disabled, forced, immediate, hover);
        if !offer.disabled && !immediate {
            button = button.on_hover(move |hovered, window, cx| {
                let _ = hover_owner.update(cx, |this, cx| {
                    let Some((_, fade)) = this.history_bottom_hover.as_mut().filter(|(owner, _)| *owner == scope) else { return; };
                    let now = this.graphics.borrow().started.elapsed().as_secs_f64();
                    fade.retarget(now, if *hovered { 1. } else { 0. }, if *hovered { 0.160 } else { 0.220 });
                    cx.notify();
                    window.refresh();
                });
            });
        }
        let button = button
            .on_click(move |event, window, cx| {
                if !crate::controls::primary_activation(event) { return; }
                let _ = root.update(cx, |this, cx| {
                    if !this.history_bottom_allowed(window, cx)
                        || this.content.update(cx, |view, cx| view.navigation_blocked(window, cx, true)) { return; }
                    if let Some(backend) = &mut this.backend {
                        backend.return_to_history_bottom(&offer, &this.content, cx);
                        cx.notify();
                    }
                });
            });
        let mut control = div().relative().size_full().block_mouse_except_scroll()
            .children((!forced).then(|| crate::chat_view::overlay_glass_layer(&glass, history_bottom_style::DIAMETER * 0.5)))
            .child(button).into_any_element();
        use gpui::AvailableSpace::Definite;
        control.prepaint_as_root(gpui::point(left, top), gpui::size(Definite(width), Definite(height)), window, cx);
        Some(control)
    }

    fn sync_inline_references(&mut self, changed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let allowed = self.inline_references_allowed(window, cx);
        let clipboard_visible = self.clipboard_surface_visible(window, cx);
        let paste_visible = allowed && clipboard_visible && !self.workbench_child_open(cx);
        if let Some(backend) = &mut self.backend {
            backend.recheck_slash_mode(allowed, &self.content, window, cx);
            if !paste_visible { backend.retire_rich_paste(); }
            backend.sync_inline_references(allowed, changed, &self.content, window, cx);
        }
    }

    fn can_dock(&mut self, window: &mut Window, cx: &mut Context<Self>, admit: bool) -> bool {
        !self.graphics.borrow().panel.is_open() && !self.tab_input_blocked(window,cx,admit)
    }

    pub(super) fn start_divider(&mut self, path: u8, focus: &FocusHandle, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.button != MouseButton::Left || !self.can_dock(window, cx, true)
            || !self.dock.begin_resize(path, event.position) { return; }
        window.focus(focus, cx);
        if !focus.is_focused(window) {
            self.dock.cancel_resize();
            return;
        }
        self.divider_grab = Some(DividerGrab {
            focus: focus.clone(), viewport: window.viewport_size(), scale: window.scale_factor(),
        });
        cx.stop_propagation();
        window.refresh();
    }

    fn cancel_divider(&mut self) -> bool {
        self.divider_grab = None;
        self.dock.cancel_resize()
    }

    fn divider_current(&self, window: &Window) -> bool {
        self.divider_grab.as_ref().is_some_and(|grab| grab.current(window))
    }

    fn divider_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let changed = if event.pressed_button == Some(MouseButton::Left)
            && self.divider_current(window) && self.can_dock(window, cx, false) {
            self.dock.move_resize(event.position)
        } else { self.cancel_divider() };
        if changed { cx.notify(); window.refresh(); }
        cx.stop_propagation();
    }

    fn divider_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.button == MouseButton::Left && self.divider_current(window) && self.can_dock(window, cx, false) {
            self.dock.finish_resize(event.position);
            self.divider_grab = None;
        } else { self.cancel_divider(); }
        cx.stop_propagation(); cx.notify(); window.refresh();
    }

    fn divider_exit(&mut self, _: &MouseExitEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_divider();
        cx.stop_propagation(); cx.notify(); window.refresh();
    }
    pub(super) fn step_divider(&mut self, path:u8, event:&KeyDownEvent, window:&mut Window, cx:&mut Context<Self>) {
        let m=event.keystroke.modifiers;
        if !m.modified() && !m.shift && !m.function && !event.prefer_character_input && self.can_dock(window,cx,true)
            && self.dock.step(path,event.keystroke.key.as_str()) { cx.stop_propagation(); cx.notify(); window.refresh(); }
    }
    pub(super) fn press_close_pane(&mut self, tab: TabId, epoch: u64, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let admitted = event.button == MouseButton::Left && self.dock.admits_close(tab, epoch)
            && self.can_dock(window, cx, true);
        self.close_press = admitted.then_some((tab, epoch, event.position));
        if !admitted {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    pub(super) fn close_pane(&mut self, tab: TabId, epoch: u64, event: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = self.close_press.take();
        if !crate::controls::primary_activation(event)
            || matches!(event, gpui::ClickEvent::Mouse(click) if press != Some((tab, epoch, click.down.position)))
            || !self.dock.admits_close(tab, epoch) || !self.can_dock(window, cx, true) {
            return;
        }
        let Some(next) = self.dock.close_pane(tab) else { return; };
        // The pressed button is about to unmount. Move keyboard routing to
        // the workspace without stealing focus from an editor in another pane.
        if !self.content.read(cx).owns_text_focus(window, cx) {
            window.focus(&self.panel_focus, cx);
        }
        if self.topbar.read(cx).selected_tab() == next {
            sync_chat_page(&self.content, &self.sidebar, &self.dock, window, cx);
        } else {
            // The established tab commit callback synchronizes the chat owner.
            self.topbar.update(cx, |view, cx| view.select(next, window, cx));
        }
        cx.stop_propagation();
        cx.notify();
        window.refresh();
    }

    fn route_unfocused_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Without a focus target GPUI sends raw down/up to its synthetic root,
        // and the global keystroke observer has no repeat bit. Use the existing
        // unstyled workspace handle only in the genuinely vacant, eligible case.
        if window.focused(cx).is_none() && !self.graphics.borrow().panel.is_open()
            && self.content.read(cx).workspace_focus_available() && !self.tab_input_blocked(window, cx, false) {
            window.focus(&self.panel_focus, cx);
        }
    }

    fn chat_mode_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !is_chat_mode_press(event) { return; }
        if self.graphics.borrow().panel.is_open() || self.dock.resizing()
            || self.graphics.borrow().sidebar.borrow().settings_request == Some(true)
            || self.tab_input_blocked(window, cx, true) { return; }
        // Sidebar owns the Settings-flight exclusion and flips the latest chat target.
        if self.sidebar.update(cx, |view, cx| view.toggle_chat_mode(window, cx)) {
            self.topbar.update(cx, |view, cx| {
                if view.cancel_gesture() { cx.notify(); window.refresh(); }
            });
            cx.stop_propagation();
            cx.notify();
        }
    }

    #[cfg(target_os = "linux")]
    fn composer_paste(&mut self, _: &gpui_base::input::Paste, window: &mut Window, cx: &mut Context<Self>) {
        if !gpui_linux::is_composer_paste_key() || self.backend.is_none()
            || !self.content.read(cx).owns_text_focus(window, cx) { return; }
        // Empty, failed, and repeated pastes must not reach the stock blocking read.
        cx.stop_propagation();
        if self.clipboard_read.is_some() || !self.clipboard_paste_allowed(window, cx)
            || self.content.update(cx, |view, cx| view.clipboard_paste_input_blocked(window, cx)) { return; }
        let Some(editor) = self.content.read(cx).clipboard_text_target(window, cx) else { return; };
        let target = self.content.update(cx, |view, cx| view.clipboard_paste_target(window, cx));
        let Some(read) = gpui_linux::request_composer_paste(target.is_some()) else { return; };
        self.clipboard_read = Some(cx.spawn_in(window, async move |this, cx| {
            let paste = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.clipboard_read = None;
                let Some(paste) = paste else { return; };
                if !this.clipboard_paste_allowed(window, cx) { return; }
                if let gpui_linux::ComposerPaste::Text(text) = paste {
                    this.content.update(cx, |view, cx| view.apply_clipboard_text(&editor, &text, window, cx));
                } else if let (Some(target), Some(payload)) = (target, clipboard_attachment::media_payload(paste)) {
                    let current = this.content.update(cx, |view, cx| view.clipboard_paste_target(window, cx));
                    if current.as_ref() == Some(&target) && let Some(backend) = &mut this.backend {
                        backend.paste_clipboard(&target, payload, &this.content, window, cx);
                        cx.notify();
                    }
                }
            });
        }));
    }

    #[cfg(target_os = "linux")]
    fn clipboard_paste_allowed(&self, window: &Window, cx: &App) -> bool {
        if !self.sidebar.read(cx).bot_target() {
            return self.backend_input_allowed(window, cx) && self.clipboard_surface_visible(window, cx)
                && !self.workbench_child_open(cx);
        }
        // The configured window still uses the async text paste adapter in
        // Bot mode; the local editor has no backend clipboard/media target.
        if !self.chat_pane_visible(window) || !window.is_window_active() || self.context_page.is_some()
            || self.project_modal.is_some() || self.dock.resizing() || cx.has_active_drag()
            || gpui_base::active_focus_trap(window, cx).is_some() { return false; }
        let graphics = self.graphics.borrow();
        let picker = graphics.picker.borrow();
        !graphics.panel.is_open() && !picker.is_busy() && !picker.closing()
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar.read(cx).row_menu_history().is_some()
            && let Some(consume) = self.sidebar.update(cx, |view, cx| view.row_menu_key(event, window, cx)) {
            if consume {
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        let key = event.keystroke.key.as_str(); let mods = event.keystroke.modifiers;
        let f12 = key == "f12" && !mods.modified() && !mods.shift && !mods.function;
        if self.sidebar.read(cx).project_dialog_open() || self.media_dialog_open(cx) || self.workbench_child_open(cx) {
            if f12 { cx.stop_propagation(); }
            return; // Dialog or child viewer owns its own key path.
        }
        if f12 {
            cx.stop_propagation();
            if event.is_held || self.graphics.borrow().closing { return; }
            self.close_press = None;
            self.cancel_divider();
            self.topbar.update(cx, |view, cx| { view.cancel_gesture(); cx.notify(); });
            let open = {
                let mut g = self.graphics.borrow_mut(); g.cancel_panel();
                let edit = g.panel.toggle(); g.apply(edit); g.panel.is_open()
            };
            if open {
                if let Some(backend) = &mut self.backend {
                    backend.set_auth_surface(false, cx);
                    backend.sync_workbench(false, cx);
                }
                self.sidebar.update(cx, |view, _| view.suspend_scroll());
            }
            self.content.update(cx, |view, cx| view.set_panel_open(open, window, cx));
            if open { window.focus(&self.panel_focus, cx); }
            cx.stop_propagation(); cx.notify(); return;
        }
        let mut g = self.graphics.borrow_mut();
        if !g.panel.is_open() {
            if gpui_base::active_focus_trap(window, cx).is_some() { return; }
            if self.settings_open {
                if key == "escape" && !mods.modified() && !mods.shift && !mods.function && !event.prefer_character_input {
                    cx.stop_propagation();
                    if !event.is_held {
                        g.sidebar.borrow_mut().settings_request = Some(false);
                        cx.notify();
                    }
                }
                return;
            }
            drop(g);
            if self.context_page.is_some() {
                if key == "escape" && !mods.modified() && !mods.shift && !mods.function && !event.is_held && !event.prefer_character_input
                    && self.set_context_page(None, window, cx)
                { cx.stop_propagation(); }
                return;
            }
            if self.dock.resizing() {
                if key=="escape" { self.cancel_divider(); cx.notify(); window.refresh(); }
                cx.stop_propagation(); return;
            }
            if matches!(key, "up" | "down" | "enter" | "tab" | "escape")
                && self.content.update(cx, |view, cx| view.slash_key(event, window, cx)) { return; }
            if key == "escape" && !mods.modified() && !mods.shift && !mods.function && !event.prefer_character_input
                && !event.is_held && self.resume_drawer_allowed(window, cx)
                && (self.content.read(cx).owns_text_focus(window, cx)
                    || window.context_stack().iter().any(|context| context.contains(crate::backend_interactions::RESUME_KEYS)))
                && self.content.read(cx).command_drawer_current(window, cx)
                && !self.content.update(cx, |view, cx| view.navigation_blocked(window, cx, false))
                && self.backend.as_mut().is_some_and(|backend| backend.cancel_resume_drawer(&self.content, window, cx)) {
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if is_chat_mode_chord(&event.keystroke) {
                self.chat_mode_key(event, window, cx);
                return;
            }
            if self.sidebar.read(cx).project_input_focused(window,cx) { return; }
            if window.focused(cx).is_some() && window.context_stack().iter().any(|c| c.contains(dock_view::DOCK_CONTROL_KEYS)) && key=="tab" {
                if !mods.modified() && !mods.function { if mods.shift { window.focus_prev(cx); } else { window.focus_next(cx); } cx.stop_propagation(); }
                return;
            }
            if mods.alt && mods.shift && !mods.platform && !mods.control && !mods.function && !event.is_held && !event.prefer_character_input {
                let edge=match key { "left"=>Some(Edge::Left), "right"=>Some(Edge::Right), "up"=>Some(Edge::Top), "down"=>Some(Edge::Bottom), _=>None };
                if let Some(edge)=edge && !self.content.read(cx).owns_text_focus(window,cx) && self.can_dock(window,cx,true)
                    && self.dock.split_selected(edge) {
                    sync_chat_page(&self.content,&self.sidebar,&self.dock,window,cx);
                    cx.stop_propagation(); cx.notify(); window.refresh(); return;
                }
            }
            if event.prefer_character_input || !self.owns_tab_keys(window, cx) { return; }
            let tab = key == "tab" && !mods.control && !mods.alt && !mods.platform && !mods.function;
            if tab && self.dock.profile()
                && window.context_stack().iter().any(|c| c.contains("PionTerminal")) {
                // The grid keeps bare Tab for terminal completion. Leave
                // Shift+Tab with terminal input too during live preedit.
                if !mods.shift || self.terminal.update(cx, |pane, cx| {
                    gpui::EntityInputHandler::marked_text_range(pane, window, cx).is_some()
                }) { return; }
            }
            let digit = mods.control && !mods.shift && !mods.alt && !mods.platform && !mods.function
                && matches!(key.as_bytes(), [b'1'..=b'9']);
            let escape = key == "escape" && !mods.modified() && !mods.shift && !mods.function;
            if !(tab || digit || escape) { return; }
            // Check the live marked range and latched preedit before any
            // shortcut can cancel a press, switch pages, or move focus.
            let blocked = self.tab_input_blocked(window, cx, !event.is_held);
            let handled = self.topbar.update(cx, |view, cx| {
                view.set_input_guard(blocked, window, cx);
                !blocked && view.shortcut(event, window, cx)
            });
            if handled || tab { cx.stop_propagation(); }
            return;
        }
        cx.stop_propagation();
        if mods.control || mods.alt || mods.platform || mods.function { return; }
        if key == "escape" {
            if event.is_held { return; }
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
            let before = g.snapshot();
            let edit = g.panel.key(action, mods.shift, &values, size);
            let persist = edit.is_some_and(|e| e.control != Control::Target);
            g.apply(edit);
            if persist && (before != g.snapshot() || g.ui_save_error.is_some()) { g.save_confirmed(); }
        }
        cx.notify();
    }
    fn down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.close_press = None;
        let mut g = self.graphics.borrow_mut();
        if !g.panel.is_open() {
            drop(g);
            if self.cancel_divider() { cx.notify(); window.refresh(); }
            let hits_tab = self.topbar.read(cx).hits_tab(event.position);
            let blocked = self.tab_input_blocked(window, cx, hits_tab && event.button == MouseButton::Left);
            self.topbar.update(cx, |view, cx| {
                if view.cancel_gesture() { cx.notify(); window.refresh(); }
                view.set_input_guard(blocked, window, cx);
            });
            if hits_tab && blocked && event.button == MouseButton::Left
                && gpui_base::active_focus_trap(window, cx).is_none() {
                cx.stop_propagation();
            }
            return;
        }
        cx.stop_propagation();
        if event.button == MouseButton::Right { g.cancel_panel(); }
        else if event.button == MouseButton::Left && !g.panel.is_dragging() {
            if let Some(renderer) = &g.renderer {
                let values = renderer.panel_values(g.paused); let size = g.logical_size;
                let before = g.snapshot();
                let (_, edit) = g.panel.pointer_down(position(event.position), size, &values);
                let persist = edit.is_some_and(|e| e.control != Control::Target);
                g.apply(edit);
                if g.panel.is_dragging() { g.drag_snapshot = before; }
                else if persist && (before != g.snapshot() || g.ui_save_error.is_some()) { g.save_confirmed(); }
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
            if let Some(before) = g.drag_snapshot.take() {
                if Some(before) != g.snapshot() || g.ui_save_error.is_some() { g.save_confirmed(); }
            }
        }
        cx.notify();
    }
    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let mut g = self.graphics.borrow_mut();
        if g.panel.is_dragging() {
            let size = g.logical_size; let edit = g.panel.pointer_move(position(event.position), size); g.apply(edit);
            if !g.panel.is_dragging() { g.drag_snapshot = None; }
            cx.notify();
        }
    }

}
impl Render for RootView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.graphics.borrow_mut().update_window(window);
        self.graphics.borrow().selected_session_glass.set(None);
        if self.divider_grab.is_some() && (!self.dock.resizing() || !self.divider_current(window)) {
            self.cancel_divider();
        }
        let (reduced, open, eligible, sidebar) = {
            let mut g = self.graphics.borrow_mut();
            // Consume the confirmed drop once, independently of F12 readiness or edits.
            let order = g.topbar.borrow_mut().pending_committed_order.take();
            if let Some(order) = order {
                if let Err(error) = g.ui_store.save_topbar_order(order) {
                    eprintln!("[pion-native] topbar order save failed; keeping the new order in this window: {error}");
                }
            }
            if let Some(layout)=self.dock.take_commit() {
                if let Err(error)=g.ui_store.save_dock_layout(&layout) { eprintln!("[pion-native] dock layout save failed; retaining local layout: {error}"); }
            }
            (g.preferences.reduced_motion, g.panel.is_open(), g.active && !g.closing, g.sidebar.clone())
        };
        let media_open = self.media_dialog_open(cx);
        if !self.resume_drawer_allowed(window, cx) && let Some(backend) = &mut self.backend {
            backend.retire_resume_drawer();
        }
        self.sync_project_picker(window, cx);
        let project_picker_open = self.project_modal.is_some();
        let (request, section_request) = {
            let mut sidebar = sidebar.borrow_mut();
            sidebar.settings_business = self.backend.as_ref().and_then(|b| b.workbench()).is_some();
            (sidebar.settings_request.take(), sidebar.settings_section_request.take())
        };
        let settings_allowed = eligible && self.context_page.is_none() && self.workbench_overlay_clear(window, cx);
        let mut entered = false;
        if let Some(settings) = request.filter(|&s| settings_allowed && s != self.settings_open) {
            // Admission precedes any blur/disable or sidebar flight. A rejected
            // click never becomes a deferred route change after the chooser/IME.
            if !settings || (!self.sidebar.update(cx, |view,cx| view.project_composing(window,cx,true))
                && self.content.update(cx, |view, cx| view.can_open_settings(window, cx))) {
                self.settings_open = settings;
                entered = settings;
                self.sidebar.update(cx, |view, cx| view.set_settings(settings, window, cx));
                if settings { sidebar.borrow_mut().section = 0; }
                else if self.panel_focus.contains_focused(window, cx) { window.blur(cx); }
            }
        }
        let slash_auth = self.slash_auth_provider.take();
        if let Some(section) = section_request.filter(|_| settings_allowed && self.settings_open) {
            sidebar.borrow_mut().section = section;
        }
        let (dialog_blocked, project_glass) = {
            let g = self.graphics.borrow();
            let picker = g.picker.borrow();
            (self.settings_open || self.context_page.is_some() || open || media_open || project_picker_open || g.closing || picker.is_busy() || picker.closing(), g.project_glass.clone())
        };
        sidebar.borrow_mut().project_dialog_blocked = dialog_blocked;
        let marks_blocked = dialog_blocked || gpui_base::active_focus_trap(window, cx).is_some()
            || self.sidebar.read(cx).project_dialog_open();
        let dialog = self.sidebar.update(cx, |view, cx| {
            view.advance(window, reduced, open, marks_blocked, cx);
            view.project_dialog(&project_glass, window, cx)
        });
        let picker_overlay = self.project_picker_overlay(window, cx);
        if dialog.is_some() || picker_overlay.is_some() { self.content.update(cx, |view, cx| view.dismiss_slash(window, cx)); }
        let unread_jump = sidebar.borrow_mut().unread_jump.take();
        let unread_jump = unread_jump.filter(|jump| {
            !open && !project_picker_open && self.context_page.is_none()
                && self.workbench_overlay_clear(window, cx)
                && self.backend.as_ref().is_some_and(|backend| backend.admits_unread_jump(jump))
                && !self.sidebar.update(cx, |view, cx| view.project_composing(window, cx, true))
                && !self.content.update(cx, |view, cx| view.navigation_blocked(window, cx, true))
        });
        if unread_jump.is_some() {
            self.settings_open = false;
            self.sidebar.update(cx, |view, cx| view.show_unread_sessions(window, cx));
        }
        let blocked = open || media_open || project_picker_open || self.tab_input_blocked(window, cx, false);
        self.dock.enabled(!blocked);
        let chat_requested=std::mem::take(&mut sidebar.borrow_mut().request_chat);
        let pending_jump = sidebar.borrow_mut().pending_jump.take().filter(|jump|
            !blocked && !marks_blocked && self.backend.as_ref().is_some_and(|backend| backend.admits_pending_jump(jump, cx)));
        let footer_selecting = pending_jump.is_some() || unread_jump.is_some();
        let window_chrome = (self.backend.is_some() && self.context_page.is_none())
            .then(|| self.window_control_allowed(window, cx));
        self.topbar.update(cx, |view, cx| {
            view.set_window_chrome(window_chrome, cx);
            view.set_input_guard(blocked, window, cx);
            if (chat_requested && !blocked) || footer_selecting { view.select(TabId::Chat,window,cx); }
            view.advance(window, reduced, open, self.settings_open, cx);
        });
        let tab_keys = open || self.owns_tab_keys(window, cx);
        let title = crate::sidebar::section_title(sidebar.borrow().section);
        let bot_target = self.sidebar.read(cx).bot_target();
        let backend_visible = self.backend_visible(window, cx);
        let owner_visible = self.backend_owner_visible(window, cx);
        if let Some(backend) = &mut self.backend {
            backend.set_active(owner_visible, cx);
            if let Some(jump) = unread_jump.filter(|jump| backend_visible && backend.admits_unread_jump(jump)) {
                backend.open_unread(&jump, cx);
            } else if let Some(jump) = pending_jump.filter(|jump| backend_visible && backend.admits_pending_jump(jump, cx)) {
                backend.request_pending_jump(jump, cx);
            } else if chat_requested && !blocked && backend_visible {
                let route = self.sidebar.read(cx).active_session();
                backend.select(route.as_deref(), cx);
            }
            backend.project_sidebar(&self.sidebar, !marks_blocked && window.is_visible() && window.is_window_active() && !cx.has_active_drag(), cx);
        }
        let row_history = self.sidebar.update(cx, |view, _| view.take_row_task_history());
        if let Some(history) = row_history.filter(|_| !blocked && !marks_blocked && !chat_requested && !footer_selecting) {
            let source = self.resolve_row_task_history(&history.target.cwd, &history.route)
                .filter(|(source, _, _)| source == &history && source.target.session_path.as_deref().is_some_and(|path|
                    self.sidebar.read(cx).row_task_history_path_visible(&source.target.cwd, path)));
            if let Some((source, view, title)) = source && self.set_context_page(Some(Destination::TaskHistory), window, cx) {
                let opened = view.update(cx, |view, cx| view.open_row_history(source.target, title, cx));
                if !opened { self.set_context_page(None, window, cx); }
            }
        }
        self.sync_workbench(window, cx);
        if self.context_page == Some(Destination::TaskHistory)
            && self.backend.as_ref().and_then(|b| b.workbench()).is_none_or(|view| !view.read(cx).task_route_current(cx))
        {
            self.context_page = None;
            self.context_scope = None;
            self.sync_workbench(window, cx);
        }
        // The context menu and project dialogs are mutually exclusive and
        // publish into the same measured optical popup slot.
        let menu_blocked = blocked || marks_blocked || !backend_visible || self.context_page.is_some()
            || chat_requested || footer_selecting || self.sidebar.read(cx).row_menu_history().is_some_and(|history| {
                self.resolve_row_task_history(&history.target.cwd, &history.route).is_none_or(|(current, _, _)| &current != history)
            });
        let session_menu_glass = self.graphics.borrow().session_menu_glass.clone();
        session_menu_glass.set(None);
        let row_menu = self.sidebar.update(cx, |view, cx| view.row_menu_overlay(menu_blocked, &session_menu_glass, window, cx));
        if row_menu.is_some() { self.content.update(cx, |view, cx| view.dismiss_slash(window, cx)); }
        sync_chat_page(&self.content, &self.sidebar, &self.dock, window, cx);
        let auth_visible = self.auth_surface_visible(window, cx);
        if let Some(backend) = &mut self.backend {
            backend.set_auth_surface(auth_visible, cx);
            if auth_visible && let Some(provider) = slash_auth {
                backend.open_slash_auth(provider.as_deref(), cx);
            }
            let forced = self.graphics.borrow().preferences.forced_colors;
            backend.auth_panel().update(cx, |panel, cx| panel.set_forced_colors(forced, cx));
            backend.project_auth(cx);
            let route = self.sidebar.read(cx).active_session().unwrap_or_default();
            if !bot_target { backend.project_chat(&self.content, &route, cx); }
            if !backend_visible {
                self.content.update(cx, |view, _| view.retire_history_images(window));
            }
        }
        self.sync_inline_references(false, window, cx);
        let media_visible = self.backend_media_visible(window, cx);
        let forced = self.graphics.borrow().preferences.forced_colors;
        let media_overlay = self.media_dialog.as_ref().and_then(|dialog| dialog.update(cx, |view, cx| {
            view.set_appearance(forced, reduced, cx);
            if !media_visible { view.retire(window, cx); }
            view.render_overlay(window, cx)
        }));
        let terminal_input = !blocked && window.is_window_active() && !cx.has_active_drag()
            && gpui_base::active_focus_trap(window, cx).is_none();
        self.sync_terminal_surface(terminal_input, window, cx);
        let settings_body = self.settings_destination().and_then(|_| self.backend.as_ref()?.workbench()).cloned();
        let (hidden, page_moving, status_moving) = self.content.update(cx, |view, cx|
            view.advance_page(self.settings_open, title, settings_body, window, reduced, open, cx));
        {
            let mut g = self.graphics.borrow_mut();
            g.composer_hidden = hidden;
            g.advance_attachment(window);
            g.page_animating = page_moving;
            g.status_animating = status_moving;
        }
        if self.settings_open && eligible && (entered || window.focused(cx).is_none()) { window.focus(&self.panel_focus, cx); }
        else if eligible && !open { self.route_unfocused_workspace(window, cx); }
        schedule_tick(window, &self.graphics, cx.entity_id());
        let graphics = self.graphics.clone();
        let down = cx.listener(Self::down);
        let divider_move = cx.listener(Self::divider_move);
        let divider_up = cx.listener(Self::divider_up);
        let exit = cx.listener(|this, event: &MouseExitEvent, window, cx| {
            this.close_press = None;
            if this.dock.resizing() { this.divider_exit(event, window, cx); }
            else if this.graphics.borrow().dock_close_lights.get().iter().any(Option::is_some) {
                cx.notify();
            }
        });
        let (move_dock, up_dock) = (self.dock.clone(), self.dock.clone());
        let (forced, now, divider_glass, close_lights) = {
            let g = self.graphics.borrow();
            (g.preferences.forced_colors, g.started.elapsed().as_secs_f64(), g.divider_glass.clone(), g.dock_close_lights.clone())
        };
        let ghost = (self.context_page.is_none()).then(|| self.topbar.read(cx).preview(window)).flatten();
        let workbench = self.backend.as_ref().and_then(|backend| backend.workbench()).cloned();
        let palette = if forced { crate::theme::NativePalette::Contrast } else { Default::default() };
        let main = if let Some(page) = self.context_page {
            let back = match page {
                Destination::Organizer | Destination::TaskHistory => "返回会话列表",
                _ => "返回对话",
            };
            div().size_full().flex().overflow_hidden()
                .when(!self.workbench_child_open(cx), |el| el.child(div().p_2().flex_shrink_0().child(
                    crate::workbench_controls::button("context-page-back", back, palette)
                        .disabled(!self.workbench_overlay_clear(window, cx))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.context_page == Some(page) { this.set_context_page(None, window, cx); }
                        })),
                )))
                .child(div().flex_1().min_w_0().min_h_0().overflow_hidden().children(workbench))
        } else {
            let surfaces = dock_view::PaneSurfaces {
                terminal: Some(self.terminal_pane()),
                git: workbench.as_ref().map(|view| view.read(cx).git()),
            };
            let workspace = dock_view::workspace(&self.dock, self.content.clone(), surfaces, self.topbar.read(cx).selected_tab(),
                dock_view::WorkspaceStyle { settings: self.settings_open, forced, visible: window.is_visible(), enabled: !blocked, reduced, now },
                &divider_glass, &close_lights, &mut self.divider_focus, cx);
            div().size_full().flex().flex_col().child(self.topbar.clone()).child(workspace)
        };
        // The original shell keeps the sidebar at the left edge. Docking and
        // contextual pages affect only the right column.
        let surface = div().size_full().flex().child(self.sidebar.clone()).child(
            div().flex_1().min_w(px(0.)).h_full().child(main),
        );
        // Close can be refused outside the conversation, where the normal
        // draft controls are hidden. Keep that reason in the window itself.
        let close_notice = self.system_close_notice.or_else(|| {
            if backend_visible && !blocked { return None; }
            self.backend.as_ref()?.close_notice()
        });
        let surface = if let Some(label) = close_notice {
            let colors = palette.colors();
            div().size_full().flex().flex_col().child(
                div().w_full().flex_shrink_0().px_2().py_1().bg(rgb(colors.panel))
                    .text_color(rgb(colors.text)).child(gpui::SharedString::from(label.to_owned())),
            ).child(div().flex_1().min_h_0().child(surface))
        } else { surface };
        let bottom_owner = cx.weak_entity();
        if self.backend.is_none() { self.graphics.borrow().history_bottom_glass.set(None); }
        let bottom = self.backend.is_some().then(|| canvas(move |_, window, cx| {
            let owner = bottom_owner.clone();
            let root = bottom_owner.upgrade()?;
            // Canvas prepaint follows the conversation subtree, so a resize,
            // composer growth or interaction panel uses the current frame's clip.
            root.update(cx, |this, cx| this.history_bottom_control(window, cx, owner, palette))
        }, |_, control, window, cx| {
            if let Some(mut control) = control { control.paint(window, cx); }
        }).absolute().inset_0().size_full());
        let workspace = div().id("glass-workspace").relative().size_full().track_focus(&self.panel_focus);
        // GPUI dispatches key bindings before raw KeyDown capture. Capture the
        // stock Input Paste action (Ctrl+V) upstream of Textarea's handler.
        #[cfg(target_os = "linux")]
        let workspace = workspace.capture_action(cx.listener(Self::composer_paste));
        workspace.key_context(if tab_keys { "PionGlassWorkspace PionGlassTabKeys" } else { WORKSPACE_KEYS })
            .when(self.backend.is_some(), |workspace| workspace.capture_key_down(cx.listener(
                |this: &mut Self, event: &KeyDownEvent, window, cx| {
                    let Some(control) = WindowControl::for_key(&event.keystroke) else { return; };
                    if event.prefer_character_input { return; }
                    cx.stop_propagation(); // Keep the window chord out of the editor and terminal.
                    if !event.is_held && this.window_control_allowed(window, cx) {
                        control.request(window);
                    }
                },
            )))
            .capture_key_down(cx.listener(Self::key))
            .capture_any_mouse_up(cx.listener(|this: &mut Self, event, window, cx| {
                this.up(event, window, cx);
                if this.backend.is_some() { cx.defer_in(window, |this, window, cx| this.sync_inline_references(true, window, cx)); }
            }))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_exit(cx.listener(|this, _: &MouseExitEvent, _, cx| { this.graphics.borrow_mut().cancel_panel(); cx.notify(); }))
            // GPUI runs capture listeners in paint order. Register F12 first:
            // the underlay has no hitbox, and an open panel owns the whole
            // window's wheel stream, including packets outside the panel.
            .child(canvas(|_, _, _| (), move |_, _, window, _| {
                // Window capture precedes child hitboxes even when a tab
                // Button or an occluding layer owns the hovered hitbox.
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture { down(event, window, cx); }
                });
                // Like the topbar gesture, a divider grab owns these packets
                // across hitboxes. Leave the existing panel handlers intact.
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && move_dock.resizing() { divider_move(event, window, cx); }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && up_dock.resizing() { divider_up(event, window, cx); }
                });
                window.on_mouse_event(move |event: &MouseExitEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture { exit(event, window, cx); }
                });
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture { return; }
                    let mut g = graphics.borrow_mut();
                    if !g.panel.is_open() { return; }
                    cx.stop_propagation();
                    if !window.is_visible() || !window.is_window_active() || g.closing { return; }
                    // A configure can arrive before the next layout. Discard
                    // input aimed at the old panel geometry; reflow owns the
                    // next frame and retires its old target.
                    if scroll_viewport(window) != (g.logical_size, g.scale) {
                        g.panel.cancel_scrolling();
                        g.scroll_last = None;
                        window.refresh();
                        return;
                    }
                    let precise = crate::controls::precise_scroll(event) || g.preferences.reduced_motion || g.preferences.forced_colors;
                    let delta = -f32::from(event.delta.pixel_delta(px(20.)).y);
                    let size = g.logical_size;
                    if g.panel.scroll_smooth_at(delta, position(event.position), size, precise) {
                        if g.panel.motion_animating() { g.scroll_last.get_or_insert_with(Instant::now); }
                        else { g.scroll_last = None; }
                        window.refresh();
                    }
                });
            }).absolute().inset_0().size_full())
            .child(surface)
            .children(bottom)
            .children(ghost)
            .children(row_menu)
            .children(dialog)
            .children(picker_overlay)
            .children(media_overlay)
    }
}

#[cfg(test)]
mod status_pacing_tests {
    use super::*;

    #[test]
    fn unchanged_ordered_layout_skips_publication_and_failed_updates_do_not_commit() {
        let mut accepted = None;
        let mut calls = 0;
        for (items, changed) in [([1, 2], true), ([1, 2], false), ([2, 1], true), ([2, 1], false)] {
            assert_eq!(sync_layout_list(&mut accepted, items.into_iter(), |_| { calls += 1; Ok(true) }).unwrap(), changed);
        }
        assert_eq!(calls, 2);
        let fail = sync_layout_list(&mut accepted, std::iter::empty(), |_| Err("rejected".into()));
        assert!(fail.is_err());
        assert_eq!(accepted.as_deref(), Some(&[2, 1][..]));
        // A new layout snapshot can map to the same effective renderer inputs.
        assert!(!sync_layout_list(&mut accepted, std::iter::empty(), |items| { assert!(items.is_empty()); Ok(false) }).unwrap());
        assert_eq!(accepted, Some(vec![]));
    }

    #[test]
    fn ordinary_layout_tracks_geometry_clip_order_and_only_accepts_successful_publication() {
        let patch = ChatGlassSurface { surface: GlassSurface {
            x: 20., y: 20., width: 96., height: 40., corner_radius: 8., viewport_width: 256., viewport_height: 160.,
        }, clip: [0., 0., 256., 160.] };
        let moved = ChatGlassSurface { surface: GlassSurface { x: 32., ..patch.surface }, ..patch };
        let clipped = ChatGlassSurface { clip: [0., 0., 128., 160.], ..moved };
        let mut accepted = None;
        let mut admitted = Vec::new();
        // The first empty snapshot still retires the renderer's default layout.
        for (ordinary, changed) in [
            (vec![], true), (vec![], false), (vec![patch], true), (vec![patch], false),
            (vec![moved], true), (vec![clipped], true), (vec![patch, clipped], true),
            (vec![clipped, patch], true), (vec![clipped, patch], false),
        ] {
            assert_eq!(LayoutGlass::sync(&mut accepted, ordinary.iter().copied(), |items| {
                assert_eq!(items, ordinary.as_slice());
                admitted.push(items.to_vec());
                Ok(true)
            }).unwrap(), changed);
        }
        assert_eq!(admitted, [vec![], vec![patch], vec![moved], vec![clipped], vec![patch, clipped], vec![clipped, patch]]);
        assert!(LayoutGlass::sync(&mut accepted, std::iter::empty(), |_| Err("rejected".into())).is_err());
        assert_eq!(accepted.as_ref().unwrap().ordinary, [clipped, patch]);
        // Effective renderer inputs may match even when the host snapshot changes.
        assert!(!LayoutGlass::sync(&mut accepted, std::iter::empty(), |items| {
            assert!(items.is_empty());
            Ok(false)
        }).unwrap());
        assert!(accepted.as_ref().unwrap().ordinary.is_empty());
    }

    fn read_bgra(device: &wgpu::Device, queue: &wgpu::Queue, target: &wgpu::Texture) -> Vec<u8> {
        let row = target.width() * 4;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("accepted underlay readback"), size: u64::from(row * target.height()),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(target.as_image_copy(), wgpu::TexelCopyBufferInfo {
            buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
        }, target.size());
        let submission = queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |result| { let _ = tx.send(result); });
        device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(std::time::Duration::from_secs(20)) }).unwrap();
        rx.try_recv().unwrap().unwrap();
        let pixels = buffer.get_mapped_range(..).unwrap().to_vec();
        buffer.unmap();
        pixels
    }

    #[test]
    #[ignore = "requires a headless Vulkan GPU"]
    fn wallpaper_status_reuses_accepted_underlay_on_fresh_targets() {
        use pion_raytrace_lab::ui_material::UiLightShape;
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN, ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()), ..Default::default()
        })).unwrap();
        let format = wgpu::TextureFormat::Bgra8UnormSrgb;
        let mut renderer = pollster::block_on(Renderer::new_shared(&adapter, device.clone(), queue.clone(),
            256, 160, format, RenderOptions::default(), false)).unwrap();
        renderer.set_image_background(1, 1, &[64, 128, 192, 255]).unwrap();
        let surface = GlassSurface { x: 24., y: 20., width: 96., height: 40., corner_radius: 8., viewport_width: 256., viewport_height: 160. };
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut reference = Vec::new();
        for reuse in [false, true] {
            let mut layout = LayoutInputs::default();
            let mut publishes = 0;
            let mut changes = 0;
            let mut resolves = 0;
            let mut cache = AcceptedUnderlay::default();
            // Cold, moving lamp twice, clean/cached, geometry edit, clean/cached,
            // no COPY_DST, clean. Restart lamp position on the second replay.
            for i in 0..10 {
                let surface = GlassSurface { x: if i >= 5 { 32. } else { surface.x }, ..surface };
                renderer.set_ui_lights(&[UiLight {
                    id: 400, center: [50. + 25. * i.min(2) as f32, 40.], viewport: [256., 160.],
                    color: [1., 0.5, 0.1], power: 2., shape: UiLightShape::Disc { radius: 3. },
                }]).unwrap();
                let items = [ChatGlassSurface { surface, clip: [0., 0., 256., 160.] }];
                let mut publish = |items: &[ChatGlassSurface]| {
                    publishes += 1;
                    let changed = renderer.set_chat_glass(items)?;
                    changes += u32::from(changed);
                    Ok(changed)
                };
                if reuse { LayoutGlass::sync(&mut layout.chat, items.into_iter(), |items| publish(items)).unwrap(); }
                else { publish(&items).unwrap(); }
                let target = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("fresh host fixture target"), size: wgpu::Extent3d { width: 256, height: 160, depth_or_array_layers: 1 },
                    mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC
                        | if i != 8 { wgpu::TextureUsages::COPY_DST } else { wgpu::TextureUsages::empty() },
                    view_formats: &[],
                });
                let dirty = renderer.needs_frame(false);
                assert_eq!(dirty, matches!(i, 0..=2 | 5), "frame {i}");
                let reused = cache.draw(&device, &queue, &target, &target.create_view(&Default::default()), reuse, dirty, |texture, view| {
                    assert_eq!(texture == &target, !reuse || dirty || i == 8, "frame {i}");
                    renderer.render_into(false, &PanelDraw::default(), 1., false, texture, view)?;
                    assert_eq!(renderer.last_accepted_optics_dispatch(), Some(matches!(i, 0..=2 | 5)), "frame {i}");
                    resolves += 1;
                    Ok(())
                }).unwrap();
                assert_eq!(reused, reuse && matches!(i, 4 | 7), "frame {i}");
                assert_eq!(cache.texture.is_some(), reuse && matches!(i, 3 | 4 | 6 | 7 | 9));
                assert_eq!(resolves, if reuse { [1, 2, 3, 4, 4, 5, 6, 6, 7, 8][i] } else { i + 1 });
                let pixels = read_bgra(&device, &queue, &target);
                if reuse {
                    assert!(pixels == reference[i], "fresh target disagreed with direct resolve at frame {i}");
                } else {
                    if matches!(i, 1 | 2 | 5) { assert!(pixels != reference[i - 1], "edit at frame {i} changed no pixels"); }
                    reference.push(pixels);
                }
            }
            assert_eq!(changes, 2);
            assert_eq!(publishes, if reuse { 2 } else { 10 });
            eprintln!("10 fresh targets (reuse={reuse}): {publishes} chat setter calls, {changes} changed snapshots, {resolves} accepted resolves");
        }
        assert_eq!(renderer.finish(), Ok(None));
        assert!(pollster::block_on(scope.pop()).is_none());
    }
}

fn sync_layout_list<T: Copy + PartialEq>(previous: &mut Option<Vec<T>>, items: impl Iterator<Item = T> + Clone,
    publish: impl FnOnce(&[T]) -> Result<bool, String>,
) -> Result<bool, String> {
    if previous.as_ref().is_some_and(|old| items.clone().eq(old.iter().copied())) { return Ok(false); }
    let next: Vec<_> = items.collect();
    let changed = publish(&next)?;
    *previous = Some(next);
    Ok(changed)
}

fn scroll_viewport(window: &Window) -> ((u32, u32), f32) {
    let viewport = window.viewport_size();
    ((f32::from(viewport.width).round().max(1.0) as u32,
      f32::from(viewport.height).round().max(1.0) as u32), window.scale_factor())
}

fn schedule_tick(window: &Window, graphics: &Graphics, workspace: gpui::EntityId) {
    { let mut state = graphics.borrow_mut(); if state.tick_pending || state.closing { return; } state.tick_pending = true; }
    let graphics = graphics.clone();
    window.on_next_frame(move |window, cx| {
        let (failed, redraw, workspace_tick, video_tick) = {
            let mut state = graphics.borrow_mut(); state.tick_pending = false;
            if let Err(error) = state.poll_video() { state.fail(error); }
            let error = state.registration_error.as_ref().and_then(|error| error.borrow().clone());
            if let Some(error) = error { state.fail(error); }
            let video_tick = state.video.as_ref().is_some_and(|video| video.needs_tick(state.media_playing()));
            let sidebar = state.sidebar.borrow();
            let workspace_tick = (state.status_animating || sidebar.session_hover_tick
                || state.dock_close_lights.animating()) && !state.closing && !state.panel.is_open()
                && !state.preferences.reduced_motion && !state.preferences.forced_colors
                && window.is_visible() && window.is_window_active();
            (state.error.is_some(), state.needs_non_status_frame(), workspace_tick, video_tick)
        };
        if failed { cx.quit(); }
        else if redraw { window.refresh(); }
        // Same single pending callback, without forcing GPUI to discard cached view paint.
        else if workspace_tick { cx.notify(workspace); }
        else if video_tick { schedule_tick(window, &graphics, workspace); }
    });
}

/// Selection commits need the same route binding as a sidebar reflow,
/// without waiting for another paint of the old button hitboxes.
fn sync_chat_page(content: &Entity<MainView>, sidebar: &Entity<SidebarView>, dock:&DockHandle, window: &mut Window, cx: &mut App) {
    let (bot, route) = sidebar.read(cx).chat_route();
    let (tab,height)=dock.chat_context();
    content.update(cx, |view, cx| {
        view.set_pane_height(height,cx);
        view.set_chat_context(bot,&route,tab,window,cx);
    });
}

fn ms(duration: std::time::Duration) -> f64 { duration.as_secs_f64() * 1000. }

struct CloseGuard(Option<Box<dyn FnOnce()>>);
impl Drop for CloseGuard { fn drop(&mut self) { if let Some(close) = self.0.take() { close(); } } }

pub fn run_with_preferences(options: RenderOptions, preferences: Preferences, background: Option<DecodedBackground>, video: Option<VideoConfig>, ui_preferences: Option<PathBuf>, backend: Option<backend_workspace::Startup>, background_dots: bool, on_close: impl FnOnce() + 'static) -> Result<(), String> {
    let _close = CloseGuard(Some(Box::new(on_close)));
    // The development launcher already allowlists PION_FRAME_PROFILE. Its `1`
    // setting remains the separate steady-frame profiler.
    let startup_probe = (std::env::var_os("PION_FRAME_PROFILE").as_deref() == Some(std::ffi::OsStr::new("startup-once"))).then(Instant::now);
    if startup_probe.is_some() && (backend.is_some() || background.is_some() || video.is_some()) {
        return Err("startup-once requires diagnostics without business paths or media".into());
    }
    options.validate()?;
    if background.is_some() && video.is_some() { return Err("background image and video are mutually exclusive".into()); }
    let video = video.map(VideoSource::start).transpose()?;
    let bounds: ComposerBounds = Rc::new(RefCell::new(None));
    let chat_frame = ChatFrameState::default();
    let slash_glass = OverlayGlass::default();
    let attachment = Rc::new(RefCell::new(GlassButtonState::default()));
    let picker = Rc::new(RefCell::new(LocalFilePicker::default()));
    let sidebar_state = Rc::new(RefCell::new(SidebarShared::default()));
    let topbar_state = Rc::new(RefCell::new(TopbarShared::default()));
    let static_wallpaper = background.is_some();
    let ui_store = Store::open(ui_preferences);
    let (dot_settings, dot_settings_error) = match ui_store.dot_background() {
        Ok(settings) => (settings, None),
        Err(error) => (crate::dot_background::DotSettings::default(), Some(format!("点阵配置读取失败，原配置保留：{error}"))),
    };
    let graphics = Rc::new(RefCell::new(GraphicsState {
        status_animating: false, static_wallpaper, underlay: AcceptedUnderlay::default(), layout_inputs: LayoutInputs::default(),
        renderer: None, background, dot_settings, dot_active: background_dots, dot_mask: None, video, pending_video: None, video_has_frame: false, video_frame_reports: 0, tick_pending: false, gpu_errors: None, gpu_device: None, registration_error: None, error_generation: 0, error: None, format: None,
        bounds: bounds.clone(), chat_frame: chat_frame.clone(), divider_glass: Default::default(),
        dock_close_lights: Default::default(), project_glass: OverlayGlass::default(), media_glass: OverlayGlass::default(), slash_glass: slash_glass.clone(), history_bottom_glass: Default::default(), selected_session_glass: Default::default(), session_menu_glass: Default::default(), composer_hidden: false, page_animating: false, attachment: attachment.clone(), picker: picker.clone(), sidebar: sidebar_state.clone(), topbar: topbar_state.clone(), logical_size: (1280, 800), scale: 1.0, active: true, paused: false,
        closing: false, finished: false, reported_frame: false, startup_probe, started: Instant::now(), scroll_last: None, clock: MotionClock::default(), preferences, options,
        panel: Panel::default(), ui_store, ui_store_ready: false, ui_save_error: None, drag_snapshot: None,
    }));
    let state = graphics.clone();
    let registration = Rc::new(RefCell::new(None)); let app_registration = registration.clone();
    gpui_platform::linux(WindowingModes::WAYLAND).with_assets(()).run(move |cx: &mut App| {
        if let Some(start) = startup_probe {
            eprintln!("[pion-startup] stage=app_ready pid={} elapsed_ms={:.3}", std::process::id(), ms(start.elapsed()));
        }
        gpui_base::init(cx); init_workspace_keys(cx); cx.set_reduce_motion(preferences.reduced_motion);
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
            window_min_size: Some(size(px(420.), px(240.))),
            app_id: Some(if startup_probe.is_some() { "dev.pion.native.startup-probe" } else { "dev.pion.native" }.into()),
            focus: startup_probe.is_none(),
            ..Default::default()
        };
        let result = cx.open_window(window_options, move |window, cx| {
            if let Some(start) = startup_probe {
                eprintln!("[pion-startup] stage=window_builder_enter elapsed_ms={:.3}", ms(start.elapsed()));
                window.set_window_title(&format!("Pion startup probe ({})", std::process::id()));
            } else {
                window.set_window_title("Pion — Glass UI · F12");
            }
            // WM, window chrome and Composer /quit share one close gate.
            let should_close = Rc::new(move |window: &mut Window, cx: &mut App| {
                if close_state.borrow().closing { return false; }
                // Keep the original system owner alive; never poll or reissue
                // a request from the close callback.
                let system_blocker = {
                    let graphics = close_state.borrow();
                    let picker = graphics.picker.borrow();
                    if picker.is_pending() {
                        Some("请完成或取消原文件选择，再次关闭窗口。")
                    } else if picker.is_busy() {
                        Some("文件选择器的收尾结果未知。请保留当前窗口，勿重新发起选择。")
                    } else { None }
                };
                let can_close = RootView::for_window(window, cx).map_or(system_blocker.is_none(), |root| root.update(cx, |root, cx| {
                    root.system_close_notice = system_blocker;
                    root.context_page = None;
                    root.context_scope = None;
                    if let Some(backend) = &mut root.backend {
                        backend.sync_workbench(false, cx);
                        backend.retire_auth_display(cx);
                    }
                    let ready = system_blocker.is_none()
                        && root.backend.as_mut().is_none_or(|backend| backend.confirm_close(&root.content, window, cx));
                    if !ready { cx.notify(); }
                    ready
                }));
                if !can_close { return false; }
                close_state.borrow_mut().finish(); true
            });
            let wm_should_close = should_close.clone();
            window.on_window_should_close(cx, move |window, cx| wm_should_close(window, cx));
            let probe_app = startup_probe.map(|_| cx.to_async());
            match HasWindowHandle::window_handle(window).map_err(|error| error.to_string()).and_then(|handle| {
                register_frame_underlay(handle.as_raw(), move |frame| {
                    let mut state = frame_state.borrow_mut();
                    let reported = state.reported_frame;
                    let size = frame.size;
                    if let Err(error) = state.draw(frame) { state.fail(error.clone()); anyhow::bail!(error); }
                    if let (Some(start), Some(app), false, true) = (startup_probe, probe_app.as_ref(), reported, state.reported_frame) {
                        // Overlay follows both successful queue submissions. Move quit to the
                        // next event-loop turn so this draw can finish its present call.
                        eprintln!("[pion-startup] stage=first_frame_submit elapsed_ms={:.3} size={}x{} present_feedback=none",
                            ms(start.elapsed()), size.0, size.1);
                        app.spawn(async move |cx| {
                            eprintln!("[pion-startup] stage=normal_quit_requested elapsed_ms={:.3}", ms(start.elapsed()));
                            cx.update(|cx| cx.quit());
                        }).detach();
                    }
                    Ok(())
                }).map_err(|error| error.to_string())
            }) {
                Ok(guard) => {
                    window_state.borrow_mut().registration_error = Some(guard.error_state());
                    *app_registration.borrow_mut() = Some(guard);
                }
                Err(error) => { window_state.borrow_mut().fail(error); quit_on_first_turn(cx); }
            }
            let content = cx.new(|cx| MainView::new(window, cx, bounds, attachment, picker, preferences.forced_colors, chat_frame)
                .with_slash_glass(slash_glass.clone()));
            let dot_settings = window_state.borrow().dot_settings.clone();
            content.update(cx, |view, cx| {
                view.set_dot_background(&dot_settings, window, cx);
                view.set_dot_background_status(dot_settings_error.clone(), cx);
            });
            if background_dots {
                let (mask, error) = match crate::dot_background::prepare_mask(&dot_settings, cx) {
                    Ok(mask) => (mask, None),
                    Err(error) => (crate::dot_background::DotMask { width: 1, height: 1, alpha: vec![0] }, Some(error)),
                };
                let mut state = window_state.borrow_mut();
                state.static_wallpaper = dot_settings.animation == "static";
                state.dot_mask = Some(mask);
                drop(state);
                let status = match (dot_settings_error.clone(), error) {
                    (Some(saved), Some(mask)) => Some(format!("{saved}；{mask}")),
                    (saved, mask) => saved.or(mask),
                };
                content.update(cx, |view, cx| view.set_dot_background_status(status, cx));
            }
            let sidebar = cx.new(|cx| SidebarView::new(window, cx, sidebar_state.clone(), preferences.forced_colors));
            let interactions = backend.as_ref().map(|_| cx.new(|cx| {
                let mut panel = InteractionPanel::new(window, cx);
                panel.set_forced_colors(preferences.forced_colors, cx);
                panel
            }));
            let media_dialog = backend.as_ref().map(|_| cx.new(|cx| MediaDialog::<Selection>::new(window, cx, preferences.forced_colors)));
            if let Some(dialog) = &media_dialog { window_state.borrow_mut().media_glass = dialog.read(cx).glass(); }
            let terminal = if let Some(startup) = &backend { startup.terminal(cx) }
                else { cx.new(|cx| crate::terminal_pane::TerminalPane::new(0, false, cx)) };
            let dock=DockHandle::default();
            let backend = backend.zip(interactions.clone()).zip(media_dialog.clone()).map(|((startup, panel), dialog)| {
                content.update(cx, |view, cx| {
                    view.enable_backend_composer(window, cx);
                    view.set_backend_panel(panel.clone(), cx);
                });
                let auth_panel = cx.new(|cx| InteractionPanel::new(window, cx));
                let mut backend = startup.attach(panel, dialog, auth_panel, terminal.clone(), cx);
                backend.mount_workbench(window, cx);
                if preferences.forced_colors && let Some(view) = backend.workbench() {
                    view.update(cx, |view, cx| view.set_palette(crate::theme::NativePalette::Contrast, cx));
                }
                backend.initialize_sidebar(&sidebar, cx);
                dock.use_profile();
                backend.layout_port.bind(dock.clone());
                backend
            });
            let restored_layout = {
                let state = window_state.borrow();
                if dock.profile() { state.ui_store.profile_dock_layout() } else { state.ui_store.dock_layout() }
            };
            if let Some(layout) = restored_layout { dock.restore(layout); }
            let page=content.clone(); let rail=sidebar.clone(); let selection=dock.clone();
            let chrome_should_close = should_close.clone();
            let topbar=cx.new(|cx| TopbarView::new(window,cx,topbar_state.clone(),preferences.forced_colors,dock.clone(),
                Box::new(move |tab,window,cx| {
                    selection.select(tab);
                    sync_chat_page(&page,&rail,&selection,window,cx);
                }),
                Box::new(move |owner, window, cx| {
                    let should_close = chrome_should_close.clone();
                    // Release the TopbarView listener's borrow before entering the shared close gate.
                    window.defer(cx, move |window, cx| {
                        if RootView::topbar_window_control_allowed(&owner, window, cx)
                            && should_close(window, cx)
                        {
                            window.remove_window();
                        }
                    });
                })));
            if let Some(order) = window_state.borrow().ui_store.topbar_order() {
                topbar.update(cx, |view, cx| view.apply_order(order.keys(), window, cx));
            }
            let root_graphics = window_state.clone();
            let root = cx.new(|cx| {
                cx.subscribe_in(&content, window, |this: &mut RootView, owner, settings: &crate::dot_background::DotSettings, window, cx| {
                    if owner != &this.content || !this.settings_open || !window.is_window_active()
                        || this.graphics.borrow().closing || this.graphics.borrow().panel.is_open()
                        || crate::sidebar::section_title(this.graphics.borrow().sidebar.borrow().section) != "外观" { return; }
                    let appearance_only = {
                        let state = this.graphics.borrow();
                        state.dot_active && state.dot_settings != *settings
                            && state.dot_settings.text == settings.text && state.dot_settings.svg_path == settings.svg_path
                    };
                    let result = if appearance_only {
                        this.graphics.borrow_mut().apply_dot_background(settings, None)
                    } else {
                        crate::dot_background::prepare_mask(settings, cx).and_then(|mask| {
                            this.graphics.borrow_mut().apply_dot_background(settings, Some(mask))
                        })
                    };
                    let status = Some(match result {
                        Ok(()) => "点阵背景已应用".to_owned(),
                        Err(error) => error,
                    });
                    this.content.update(cx, |view, cx| view.set_dot_background_status(status, cx));
                    cx.notify();
                    window.refresh();
                }).detach();
                cx.on_focus_lost(window, |this: &mut RootView, window, cx| this.route_unfocused_workspace(window, cx)).detach();
                cx.observe_window_activation(window, |this: &mut RootView, window, cx| {
                    if !window.is_window_active() {
                        if let Some(backend) = &mut this.backend { backend.retire_resume_drawer(); }
                        this.close_press = None;
                        this.cancel_divider();
                        this.dock.enabled(false);
                        if let Some(backend) = &mut this.backend {
                            backend.sync_workbench(false, cx);
                            backend.set_auth_surface(false, cx);
                            backend.retire_inline_references(cx);
                            backend.retire_media_input(false, window, cx);
                            backend.retire_markdown_link_display();
                            backend.retire_slash_mode_display();
                        }
                    }
                    this.graphics.borrow_mut().window_changed(window); cx.notify();
                }).detach();
                cx.observe_window_bounds(window, |this: &mut RootView, window, cx| {
                    this.close_press = None;
                    this.cancel_divider();
                    this.dock.enabled(false);
                    this.graphics.borrow_mut().window_changed(window); cx.notify();
                }).detach();
                let visible_state = root_graphics.clone();
                let visible_dock = dock.clone();
                window.observe_window_visibility(move |_, window, _| {
                    if !window.is_visible() { visible_dock.enabled(false); }
                    visible_state.borrow_mut().window_changed(window); window.refresh();
                }).detach();
                cx.observe_window_visibility(window, |this: &mut RootView, _, window, cx| {
                    if !window.is_visible() { this.sync_terminal_surface(false, window, cx); }
                }).detach();
                if let Some(dialog) = &media_dialog {
                    cx.observe(dialog, |_, _, cx| cx.notify()).detach();
                    cx.subscribe_in(dialog, window, |this: &mut RootView, _, event: &MediaDialogRequest<Selection>, window, cx| {
                        let allowed = this.backend_media_visible(window, cx) && window.is_window_active();
                        if let Some(backend) = &mut this.backend { backend.media_action(event, allowed, &this.content, window, cx); cx.notify(); }
                    }).detach();
                    cx.subscribe_in(&content, window, |this: &mut RootView, _, event: &BackendPickedFiles, window, cx| {
                        // A native chooser can return before its window regains activation.
                        if !this.backend_media_visible(window, cx) || this.media_dialog_open(cx)
                            || gpui_base::active_focus_trap(window, cx).is_some()
                            || (event.dropped && !window.is_window_active()) { return; }
                        if let Some(backend) = &mut this.backend { backend.picked_files(event, &this.content, window, cx); cx.notify(); }
                    }).detach();
                }
                if let Some(view) = backend.as_ref().and_then(|backend| backend.workbench()) {
                    cx.subscribe_in(&sidebar, window, |this: &mut RootView, owner, event: &project_picker::OpenProjectPicker, window, cx| {
                        if owner == &this.sidebar { this.open_project_picker(event, window, cx); }
                    }).detach();
                    cx.subscribe_in(&sidebar, window, |this: &mut RootView, sidebar, event: &crate::sidebar::organizer::OrganizerIntent, window, cx| {
                        if *sidebar == this.sidebar { this.open_sidebar_organizer(event, window, cx); }
                    }).detach();
                    cx.subscribe(view, |this: &mut RootView, view, event: &crate::p4_sessions::OrganizerProjection, cx| {
                        if let Some(backend) = &this.backend && backend.workbench() == Some(&view) {
                            backend.project_sidebar_organizer(&this.sidebar, event, cx);
                        }
                    }).detach();
                    cx.observe(view, |_: &mut RootView, _, cx| cx.notify()).detach();
                    // GitTree is a second projection of GitPanel, not its Render impl.
                    let git = view.read(cx).git();
                    cx.observe_in(&git, window, |this: &mut RootView, _, window, cx| {
                        if this.dock_page_exposed(TabId::GitTree, window) { cx.notify(); }
                    }).detach();
                    cx.subscribe_in(view, window, |this: &mut RootView, view, event: &crate::business_wire::BusinessRequest, window, cx| {
                        let tab = if event.params["operation"] == "history" { TabId::GitTree } else { TabId::Review };
                        let dock_allowed = this.dock_page_exposed(tab, window) && this.dock_git_allowed(window, cx);
                        let allowed = (this.workbench_input_allowed(window, cx) || dock_allowed) && !this.workbench_child_open(cx);
                        if let Some(backend) = &mut this.backend && backend.workbench() == Some(&view) {
                            backend.workbench_request(event, allowed, cx);
                        }
                    }).detach();
                    cx.subscribe_in(view, window, |this: &mut RootView, _, event: &crate::p4_capabilities::ModeChanged, window, cx| {
                        let allowed = this.workbench_input_allowed(window, cx) && !this.workbench_child_open(cx);
                        if let Some(backend) = &mut this.backend { backend.workbench_mode_changed(event, allowed, cx); }
                    }).detach();
                    cx.subscribe(view, |_: &mut RootView, _, _: &crate::p4_tasks::child_session_view::ChildSurfaceEvent, cx| cx.notify()).detach();
                    cx.subscribe_in(view, window, |this: &mut RootView, view, event: &crate::p4_sessions::RewindAction, window, cx| {
                        let exposed = this.workbench_input_allowed(window, cx) && !this.workbench_child_open(cx);
                        if let Some(backend) = &mut this.backend && backend.workbench() == Some(&view) {
                            backend.rewind_action(event, exposed, &this.content, window, cx);
                            cx.notify();
                        }
                    }).detach();
                    use crate::business_workbench::{GitWorktreeSwitch, SessionOpenIntent, SessionOperationReceipt};
                    cx.subscribe_in(view, window, |this: &mut RootView, view, event: &GitWorktreeSwitch, window, cx| {
                        let exposed = this.dock_git_allowed(window, cx) && this.dock_page_exposed(TabId::Review, window);
                        let scope = view.read(cx).scope().clone();
                        let generation = view.read(cx).navigation_revision();
                        let cwd = if exposed && event.confirmed { view.update(cx, |view, cx| view.take_switch(event, cx)) } else { None };
                        if let Some(backend) = &mut this.backend {
                            backend.workbench_git_switch(event, cwd, &scope, generation, exposed, &this.content, window, cx);
                        }
                        cx.notify();
                    }).detach();
                    cx.subscribe_in(view, window, |this: &mut RootView, view, event: &SessionOpenIntent, window, cx| {
                        let exposed = this.workbench_input_allowed(window, cx) && !this.workbench_child_open(cx);
                        if let Some(backend) = &mut this.backend {
                            let before = backend.workbench_selection_revision();
                            backend.open_workbench_archive(event, &view.read(cx).scope().clone(), exposed, &this.content, window, cx);
                            if backend.workbench_selection_revision() != before { this.set_context_page(None, window, cx); }
                        }
                        cx.notify();
                    }).detach();
                    cx.subscribe_in(view, window, |this: &mut RootView, view, event: &SessionOperationReceipt, window, cx| {
                        if !event.is_open_result() { return; }
                        let exposed = this.workbench_input_allowed(window, cx) && !this.workbench_child_open(cx);
                        let scope = view.read(cx).scope().clone();
                        let generation = view.read(cx).navigation_revision();
                        if let Some(backend) = &mut this.backend
                            && !backend.open_workbench_effect(event, &scope, generation, exposed, &this.content, window, cx)
                        {
                            view.update(cx, |view, cx| view.open_not_admitted(event, cx));
                        }
                        cx.notify();
                    }).detach();
                    view.update(cx, |view, cx| view.set_switch_available(true, cx));
                }
                if let Some(panel) = interactions {
                    cx.subscribe_in(&sidebar, window, |this: &mut RootView, owner, intent: &NewDraftIntent, window, cx| {
                        if owner == &this.sidebar { this.open_new_draft(intent, window, cx); }
                    }).detach();
                    cx.observe_window_visibility(window, |this: &mut RootView, _, window, cx| {
                        if !window.is_visible() && let Some(backend) = &mut this.backend {
                            backend.retire_resume_drawer();
                            backend.retire_media_input(true, window, cx);
                            backend.sync_workbench(false, cx);
                            backend.set_auth_surface(false, cx);
                            backend.retire_inline_references(cx);
                            backend.retire_slash_mode_display();
                        }
                    }).detach();
                    cx.observe_in(&content, window, |this: &mut RootView, _, window, cx| {
                        // Tab commits can hide a page ahead of the next root render.
                        if !this.dock_page_exposed(TabId::Terminal, window) {
                            this.sync_terminal_surface(false, window, cx);
                        }
                        if !this.auth_surface_visible(window, cx) && let Some(backend) = &mut this.backend {
                            if backend.set_auth_surface(false, cx) { cx.notify(); }
                        }
                        this.sync_inline_references(true, window, cx);
                    }).detach();
                    cx.observe_keystrokes(|this: &mut RootView, _, window, cx| {
                        this.sync_inline_references(true, window, cx);
                    }).detach();
                    cx.subscribe_in(&panel, window, |this: &mut RootView, _, event: &InlineReferenceRequest, window, cx| {
                        if !this.inline_references_allowed(window, cx) || this.content.update(cx, |view, cx| view.navigation_blocked(window, cx, true)) { return; }
                        if let Some(backend) = &mut this.backend {
                            backend.inline_reference_action(event, &this.content, window, cx);
                            cx.notify();
                        }
                    }).detach();
                    cx.subscribe_in(&content, window, |this: &mut RootView, owner, event: &crate::chat_view::MarkdownLinkIntent, window, cx| {
                        if owner != &this.content || !this.inline_references_allowed(window, cx)
                            || this.content.update(cx, |view, cx| view.navigation_blocked(window, cx, false)) { return; }
                        if let Some(backend) = &mut this.backend {
                            if event.code().is_some() {
                                if !this.graphics.borrow().closing {
                                    backend.copy_markdown_code(event, &owner, window, cx);
                                }
                            } else {
                                backend.open_markdown_link(event, &owner, window, cx);
                                cx.notify();
                            }
                        }
                    }).detach();
                    cx.subscribe_in(&content, window, |this: &mut RootView, owner, event: &crate::chat_view::SessionControlRequest, window, cx| {
                        if owner != &this.content || !this.history_bottom_allowed(window, cx)
                            || this.graphics.borrow().closing { return; }
                        if let Some(backend) = &mut this.backend {
                            backend.session_control(event, &owner, window, cx);
                            cx.notify();
                        }
                    }).detach();
                    cx.subscribe_in(&content, window, move |this: &mut RootView, owner, event: &crate::composer_view::BackendComposerEvent, window, cx| {
                        if owner != &this.content || !this.backend_input_allowed(window, cx) { return; }
                        if let crate::composer_view::BackendComposerEvent::Command { route, draft } = event
                            && pion_native_dev::conversation_state::desktop_command_name(&draft.text) == Some("clone")
                        {
                            if this.clone_drawer_allowed(window, cx)
                                && !this.sidebar.update(cx, |view, cx| view.project_composing(window, cx, true))
                            {
                                this.sync_workbench(window, cx);
                                if let Some(backend) = &mut this.backend {
                                    backend.clone_slash(route, draft, &this.content, window, cx);
                                }
                                cx.notify();
                            }
                            return;
                        }
                        if let crate::composer_view::BackendComposerEvent::Command { route, draft } = event
                            && let Some(admitted) = this.backend.as_mut().and_then(|backend| backend.verification_slash(route, draft, &this.content, window, cx))
                        {
                            if admitted && this.set_context_page(Some(Destination::Verification), window, cx) {
                                this.content.update(cx, |view, cx| view.clear_backend_command(route, draft, window, cx));
                            }
                            cx.notify();
                            return;
                        }
                        if let crate::composer_view::BackendComposerEvent::Command { draft, .. } = event
                            && pion_native_dev::conversation_state::desktop_command_name(&draft.text) == Some("resume")
                            && !this.resume_drawer_allowed(window, cx) { return; }
                        if matches!(event, crate::composer_view::BackendComposerEvent::Command { draft, .. }
                            if matches!(pion_native_dev::conversation_state::desktop_command_name(&draft.text), Some("plan" | "yolo")))
                            && !this.inline_references_allowed(window, cx) { return; }
                        let Some(backend) = &mut this.backend else { return; };
                        let close = backend.composer(event, &this.content, &this.sidebar, window, cx);
                        cx.notify();
                        if let Some((selection, draft)) = close {
                            let root_id = cx.entity_id();
                            let should_close = should_close.clone();
                            // The WM gate updates RootView; release this subscription's borrow first.
                            window.defer(cx, move |window, cx| {
                                let Some(root) = RootView::for_window(window, cx).filter(|root| root.entity_id() == root_id) else { return; };
                                let current = root.update(cx, |root, cx| {
                                    root.backend_input_allowed(window, cx) && !root.graphics.borrow().closing
                                        && root.backend.as_ref().is_some_and(|backend| {
                                            backend.composer_close_selection(&selection.route, &draft, &root.content, window, cx).as_ref() == Some(&selection)
                                        })
                                });
                                if current && should_close(window, cx) { window.remove_window(); }
                            });
                        }
                    }).detach();
                    cx.subscribe_in(&panel, window, |this: &mut RootView, _, event: &InteractionRequest, window, cx| {
                        let allowed = this.backend_input_allowed(window, cx);
                        if let Some(backend) = &mut this.backend { backend.interaction(event, allowed, cx); }
                    }).detach();
                    cx.subscribe_in(&panel, window, |this: &mut RootView, _, event: &WorkspaceRequest, window, cx| {
                        if event.action.is_queue() && !this.content.read(cx).queue_drawer_current(window, cx) { return; }
                        if !this.backend_input_allowed(window, cx) || this.content.update(cx, |view, cx| view.navigation_blocked(window, cx, true)) { return; }
                        if matches!(event.action, WorkspaceAction::CloneSession(..)) {
                            if this.clone_drawer_allowed(window, cx) && this.content.read(cx).command_drawer_current(window, cx)
                                && !this.sidebar.update(cx, |view, cx| view.project_composing(window, cx, true))
                                && let Some(backend) = &mut this.backend
                            {
                                backend.clone_drawer_action(event, &this.content, window, cx);
                                cx.notify();
                            }
                            return;
                        }
                        if event.action.is_resume() && !this.resume_drawer_allowed(window, cx) { return; }
                        let mode_choice = event.action.is_slash_mode();
                        let model_choice = matches!(event.action, WorkspaceAction::Model(..));
                        if (mode_choice || model_choice) && !this.content.read(cx).command_drawer_current(window, cx) { return; }
                        if mode_choice && !this.inline_references_allowed(window, cx) { return; }
                        if (model_choice || event.action == WorkspaceAction::OpenModels)
                            && (!this.history_bottom_allowed(window, cx) || this.graphics.borrow().closing) { return; }
                        if let Some(backend) = &mut this.backend {
                            match event.action {
                                WorkspaceAction::DraftMedia => backend.open_media(event.revision, &this.content, window, cx),
                                _ => backend.action(event, &this.content, window, cx),
                            }
                            cx.notify();
                        }
                    }).detach();
                    if let Some(auth) = backend.as_ref().map(|backend| backend.auth_panel().clone()) {
                        cx.subscribe_in(&auth, window, |this: &mut RootView, _, event: &WorkspaceRequest, window, cx| {
                            let visible = this.auth_surface_visible(window, cx);
                            if let Some(backend) = &mut this.backend {
                                backend.set_auth_surface(visible, cx);
                                if visible && event.action.is_auth() { backend.action(event, &this.content, window, cx); }
                                cx.notify();
                            }
                        }).detach();
                    }
                    cx.spawn_in(window, async move |this, cx| {
                        loop {
                            cx.background_executor().timer(std::time::Duration::from_millis(25)).await;
                            let keep = this.update_in(cx, |this: &mut RootView, window, cx| {
                                this.sync_project_picker(window, cx);
                                let visible = this.backend_visible(window, cx);
                                let owner_visible = this.backend_owner_visible(window, cx);
                                let (submitted, history_visible) = {
                                    let graphics = this.graphics.borrow();
                                    (graphics.reported_frame && !graphics.closing,
                                        visible && this.context_page.is_none() && !graphics.panel.is_open() && !graphics.sidebar.borrow().request_chat)
                                };
                                let media_visible = this.backend_media_visible(window, cx);
                                let clipboard_visible = this.clipboard_surface_visible(window, cx) && !this.workbench_child_open(cx);
                                let references_allowed = this.inline_references_allowed(window, cx);
                                let history_input_allowed = history_visible && references_allowed;
                                let bottom_allowed = history_input_allowed && !this.workbench_child_open(cx);
                                let tool_images_visible = bottom_allowed && this.content.read(cx).queue_drawer_current(window, cx);
                                let auth_visible = this.auth_surface_visible(window, cx);
                                let Some(backend) = &mut this.backend else { return false; };
                                let visibility_changed = backend.set_active(owner_visible, cx);
                                this.sync_workbench(window, cx);
                                let workbench_visible = (this.clone_drawer_allowed(window, cx)
                                    && this.backend.as_ref().is_some_and(|backend| backend.clone_drawer_current(cx)))
                                    || this.workbench_input_allowed(window, cx) || this.dock_git_allowed(window, cx);
                                let Some(backend) = &mut this.backend else { return false; };
                                let auth_changed = backend.set_auth_surface(auth_visible, cx);
                                backend.sync_workbench(workbench_visible, cx);
                                backend.retire_history_bottom(bottom_allowed, &this.content, cx);
                                let (keep, changed) = backend.poll(submitted, history_visible, history_input_allowed, tool_images_visible, media_visible, references_allowed, clipboard_visible, &this.content, window, cx);
                                backend.sync_workbench(workbench_visible, cx);
                                let destination_committed = backend.take_workbench_destination_committed();
                                if destination_committed && this.context_page.is_some() {
                                    this.context_page = None;
                                    this.context_scope = None;
                                    this.sync_workbench(window, cx);
                                    cx.notify();
                                }
                                this.take_command_pane(history_input_allowed, window, cx);
                                if changed || visibility_changed || auth_changed { cx.notify(); }
                                keep
                            });
                            if !matches!(keep, Ok(true)) { break; }
                        }
                    }).detach();
                }
                RootView { terminal, content, sidebar, topbar, dock, graphics: root_graphics, panel_focus: cx.focus_handle(),
                    divider_focus: BTreeMap::new(), divider_grab: None, close_press: None, settings_open: false, context_page: None, slash_auth_provider: None, context_scope: None,
                    history_bottom_hover: None, backend, system_close_notice: None,
                    #[cfg(target_os = "linux")]
                    clipboard_read: None,
                    media_dialog, project_modal: None }
            });
            cx.new(|cx| gpui_base::Root::new(root, window, cx))
        });
        match result {
            Ok(_) if startup_probe.is_none() => cx.activate(true),
            Ok(_) => {},
            Err(error) => { graphics_error(&state, error.to_string()); quit_on_first_turn(cx); }
        }
    });
    graphics.borrow_mut().finish();
    drop(registration.borrow_mut().take());
    let error = graphics.borrow().error.clone();
    error.map_or(Ok(()), Err)
}
fn graphics_error(state: &Graphics, error: String) { state.borrow_mut().fail(error); }
fn quit_on_first_turn(cx: &mut App) {
    // Linux starts calloop after the application's launch closure returns.
    cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_tab_keys_outrank_root_and_textarea_in_the_real_keymap() {
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let keymap = cx.key_bindings();
            let resolve = |key: &'static str, path: &[&str]| {
                let stroke = gpui::Keystroke::parse(key).unwrap();
                let contexts: Vec<_> = path.iter().map(|name| gpui::KeyContext::parse(name).unwrap()).collect();
                let (bindings, pending) = keymap.borrow().bindings_for_input(&[stroke], &contexts);
                assert!(!pending);
                bindings.into_iter().map(|binding| binding.action().name()).collect::<Vec<_>>()
            };
            let textarea = ["Root", "PionGlassWorkspace PionGlassTabKeys", "Input"];
            let baseline = resolve("tab", &textarea);
            assert!(baseline[0].ends_with("IndentInline"));
            let foreign_input = ["Root", WORKSPACE_KEYS, "Input"];
            let outer_input = ["Root", "Input"];
            let other_ctrl_keys = ["ctrl-shift-tab", "ctrl-alt-tab", "ctrl-1", "ctrl-9"];
            let other_baseline = other_ctrl_keys.map(|key| resolve(key, &textarea));
            assert!(resolve("ctrl-tab", &textarea).is_empty());
            // A focused workspace reserves the chord before raw capture, even
            // against an action bound deeper in its Input context.
            cx.bind_keys([gpui::KeyBinding::new("ctrl-tab", gpui_base::input::IndentInline, Some("Input"))]);
            // A context-free fallback is resolved at the focused depth.
            // Register it early so the scene reservation wins at equal depth.
            cx.bind_keys(["tab", "shift-tab"].map(|key| {
                gpui::KeyBinding::new(key, gpui_base::input::IndentInline, None)
            }));
            init_workspace_keys(cx);
            assert!(resolve("ctrl-tab", &textarea).is_empty());
            let project_search = ["Root", WORKSPACE_KEYS, "PionProjectSearch", "Input"];
            assert!(resolve("ctrl-tab", &project_search).is_empty());
            assert_eq!(resolve("tab", &project_search), resolve("tab", &foreign_input));
            assert!(!resolve("ctrl-tab", &foreign_input).is_empty());
            assert!(!resolve("ctrl-tab", &outer_input).is_empty());
            assert!(resolve("ctrl-tab", &[]).is_empty());
            assert_eq!(other_ctrl_keys.map(|key| resolve(key, &textarea)), other_baseline);
            let scene = ["Root", "PionGlassWorkspace PionGlassTabKeys"];
            for key in ["tab", "shift-tab"] {
                assert!(resolve(key, &textarea).is_empty());
                assert!(resolve(key, &scene).is_empty());
                assert!(!resolve(key, &foreign_input).is_empty());
                assert!(!resolve(key, &["Root"]).is_empty());
                assert!(!resolve(key, &[]).is_empty()); // No workspace reservation outside its scene.
            }
            for key in ["ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8", "ctrl-9", "f12"] {
                assert!(resolve(key, &textarea).is_empty(), "{key} must reach workspace capture");
            }
            assert_eq!(resolve("tab", &["Root", "Input"])[0], baseline[0]);
            assert!(!resolve("shift-enter", &textarea).is_empty());
            let slash = ["Root", "PionGlassWorkspace PionGlassTabKeys", "PionSlashActive", "Input"];
            assert!(resolve("tab", &slash).is_empty(), "completion gets raw Tab before navigation");
            for key in ["up", "down", "enter", "escape"] {
                assert!(!resolve(key, &textarea).is_empty());
                assert!(resolve(key, &slash).is_empty(), "visible slash panel owns {key}");
            }
            assert_eq!(resolve("shift-enter", &slash), resolve("shift-enter", &textarea));
            // calloop resets its stop flag when run starts; quit on its first turn.
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn chat_mode_admits_only_a_fresh_exact_binding_press() {
        let mut event = KeyDownEvent {
            keystroke: gpui::Keystroke::parse("ctrl-tab").unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        assert!(is_chat_mode_press(&event));
        event.is_held = true;
        assert!(!is_chat_mode_press(&event));
        event.is_held = false;
        event.prefer_character_input = true;
        assert!(!is_chat_mode_press(&event));
        event.prefer_character_input = false;
        event.keystroke.modifiers.function = true;
        assert!(!is_chat_mode_press(&event));
        for key in ["tab", "shift-tab", "ctrl-shift-tab", "ctrl-alt-tab", "super-ctrl-tab", "ctrl-1"] {
            event.keystroke = gpui::Keystroke::parse(key).unwrap();
            assert!(!is_chat_mode_press(&event), "{key}");
        }
    }

    #[test]
    fn native_text_outline_maps_only_the_held_title_to_physical_pixels() {
        assert_eq!(native_text_outline(1.5, false, None), Some(TextOutline { radius: 1.5, title_glow: None }));
        let held = Some(HeldTitle { bounds: [20., 30., 68., 62.], strength: 0.7 });
        let glow = native_text_outline(1.5, false, held).unwrap().title_glow.unwrap();
        assert_eq!(glow.bounds, [30., 45., 102., 93.]);
        assert_eq!(glow.strength, 0.7);
        let blue = gpui::rgb(pion_raytrace_lab::ui_material::UI_BLUE_SRGB);
        assert_eq!(glow.color, [blue.r, blue.g, blue.b]);
        assert_eq!(native_text_outline(1.5, true, held), None);
    }
}
