//! GPUI owns the window, input/IME and presentation; raytrace supplies the material.
use std::{cell::{Cell, RefCell}, collections::BTreeMap, future::{Future, poll_fn}, path::PathBuf,
    pin::{Pin, pin}, rc::Rc, sync::Arc, task::Poll, time::{Duration, Instant}};
use gpui::{prelude::*, canvas, div, px, rgb, size, AnyElement, App, Bounds, Context, DispatchPhase, ElementId, Entity, FocusHandle,
    GlobalElementId, InspectorElementId, KeyDownEvent, LayoutId,
    MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render,
    ScrollEvent, Size, Window, WindowBounds, WindowOptions, WindowingModes};
use gpui_wgpu::{register_frame_underlay, DeviceErrorState, FramePhase, SenderGlow, TextOutline, TitleGlow, UnderlayFrame, wgpu};
use raw_window_handle::HasWindowHandle;
use pion_raytrace_lab::{appearance::SettingsSnapshot, dot_matrix::DotAnimation, glass_surface::{ChatGlassSurface, GlassSurface}, ui_material::{UiEmission, UiLight, UiMaterialSnapshot}, panel::{Control, DrawCommand, Panel, PanelDraw, PanelEdit, PanelKey},
    preferences::Preferences, renderer::{RenderOptions, Renderer}};
use pion_ui::effects::motion::MotionClock;
#[path = "clipboard_attachment.rs"]
pub(crate) mod clipboard_attachment;
mod history_bottom_style;
#[path = "glass_window/oneiron_home.rs"]
mod oneiron_home;
pub(crate) mod project_picker;
#[path = "glass_window/startup.rs"]
mod startup;
mod shutdown;

use crate::{background_image::DecodedBackground, background_video::{VideoConfig, VideoFrame, VideoSource}, composer_view::{AttachmentControl, ComposerBounds, MainView}, controls::GlassButtonState, system::{file_picker::{LocalFilePicker, Picker}, ui_preferences::Store}};

use crate::{backend_chat::Selection, backend_interactions::{InlineReferenceRequest, InteractionPanel, InteractionRequest, WorkspaceAction, WorkspaceRequest},
    backend_models::{ModelAction, ModelSearch}, backend_workspace, composer_view::BackendPickedFiles, media_dialog::{MediaDialog, MediaDialogRequest}};
use crate::chat_view::{ChatFrameState, OverlayGlass};
use crate::controls::content_glass::{self, SurfaceLevel};
use crate::dot_background::{PreparedBackground, SvgPlayback, SvgRaster, WallpaperSettings, prepare_background};
use crate::sidebar::{NewDraftIntent, SidebarShared, SidebarState, SidebarView};
use crate::business_workbench::{BusinessScope, Destination};
use pion_native_dev::{agent_client::HistoryWakeReceiver, conversation_state::ConversationTarget};
use crate::topbar::{HeldTitle, OneironNav, TabId, TopbarShared, TopbarState, TopbarView, WindowControl};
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
    gpu_watch: Option<gpui::Task<()>>,
    gpu_paused: Option<Rc<Cell<bool>>>,
    window: Option<gpui::AnyWindowHandle>,
    background: Option<DecodedBackground>,
    wallpaper_settings: WallpaperSettings,
    oneiron: bool,
    pending_wallpaper: Option<PreparedBackground>,
    svg: Option<SvgFrames>,
    svg_task_running: bool,
    video: Option<VideoSource>,
    pending_video: Option<VideoFrame>,
    video_has_frame: bool,
    video_frame_reports: u8,
    tick_pending: bool,
    gpu_errors: Option<Arc<DeviceErrorState>>,
    gpu_device: Option<wgpu::Device>,
    gpu_identity_changed: bool,
    registration_error: Option<Rc<RefCell<Option<String>>>>,
    error_generation: u64,
    error: Option<String>,
    format: Option<wgpu::TextureFormat>,
    bounds: ComposerBounds,
    chat_frame: ChatFrameState,
    content_glass: content_glass::Frame,
    divider_glass: dock_view::DividerGlass,
    dock_close_lights: dock_view::DockCloseLights,
    project_glass: OverlayGlass,
    media_glass: OverlayGlass,
    history_bottom_glass: OverlayGlass,
    selected_session_glass: OverlayGlass,
    session_card_glass: Rc<RefCell<Vec<ChatGlassSurface>>>,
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
    sidebar_glass: Rc<Cell<Option<GlassSurface>>>,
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
    normal_front: Vec<(ChatGlassSurface, f32, bool)>,
    cards: Vec<ChatGlassSurface>,
    transcript: Vec<(ChatGlassSurface, f32, bool)>,
}

impl LayoutGlass {
    #[cfg(test)]
    fn sync(previous: &mut Option<Self>, ordinary: impl Iterator<Item = ChatGlassSurface> + Clone,
        publish: impl FnOnce(&[ChatGlassSurface]) -> Result<bool, String>,
    ) -> Result<bool, String> {
        Self::sync_depth(previous, ordinary, std::iter::empty(), std::iter::empty(), |ordinary, _, _| publish(ordinary))
    }

    #[cfg(test)]
    fn sync_depth(previous: &mut Option<Self>, ordinary: impl Iterator<Item = ChatGlassSurface> + Clone,
        front: impl Iterator<Item = (ChatGlassSurface, f32)> + Clone,
        cards: impl Iterator<Item = ChatGlassSurface> + Clone,
        publish: impl FnOnce(&[ChatGlassSurface], &[(ChatGlassSurface, f32)], &[ChatGlassSurface]) -> Result<bool, String>,
    ) -> Result<bool, String> {
        Self::sync_scoped(previous, ordinary, front.map(|(face, z)| (face, z, false)), cards, std::iter::empty(), |ordinary, front, cards, _| {
            let front: Vec<_> = front.iter().map(|&(face, z, _)| (face, z)).collect();
            publish(ordinary, &front, cards)
        })
    }

    fn sync_scoped(previous: &mut Option<Self>, ordinary: impl Iterator<Item = ChatGlassSurface> + Clone,
        normal_front: impl Iterator<Item = (ChatGlassSurface, f32, bool)> + Clone,
        cards: impl Iterator<Item = ChatGlassSurface> + Clone,
        transcript: impl Iterator<Item = (ChatGlassSurface, f32, bool)> + Clone,
        publish: impl FnOnce(&[ChatGlassSurface], &[(ChatGlassSurface, f32, bool)], &[ChatGlassSurface], &[(ChatGlassSurface, f32, bool)]) -> Result<bool, String>,
    ) -> Result<bool, String> {
        if previous.as_ref().is_some_and(|old| ordinary.clone().eq(old.ordinary.iter().copied())
            && normal_front.clone().eq(old.normal_front.iter().copied()) && cards.clone().eq(old.cards.iter().copied())
            && transcript.clone().eq(old.transcript.iter().copied())) { return Ok(false); }
        let ordinary = ordinary.collect::<Vec<_>>();
        let normal_front = normal_front.collect::<Vec<_>>();
        let cards = cards.collect::<Vec<_>>();
        let transcript = transcript.collect::<Vec<_>>();
        let changed = publish(&ordinary, &normal_front, &cards, &transcript)?;
        *previous = Some(Self { ordinary, normal_front, cards, transcript });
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

struct SvgFrames {
    source: Arc<SvgPlayback>,
    clock: MotionClock,
    was_playing: bool,
    epoch: u64,
    uploaded: f64,
    reported: bool,
    pending: Option<(f64, SvgRaster)>,
}

impl SvgFrames {
    fn new(source: Arc<SvgPlayback>) -> Self {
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

fn install_wallpaper(renderer: &mut Renderer, source: &PreparedBackground,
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
    fn apply_wallpaper(&mut self, settings: &WallpaperSettings, source: Option<PreparedBackground>) -> Result<(), String> {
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
    fn moving(&self) -> bool {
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
    fn settle_clock(&mut self) {
        self.settle_svg_clock();
        if let Err(error) = self.poll_video() { self.fail(error); }
        let running = self.moving();
        let seconds = self.clock.advance(self.started.elapsed(), running);
        if let Some(renderer) = &mut self.renderer { renderer.set_scene_time(seconds); }
    }
    fn apply(&mut self, edit: Option<PanelEdit>) {
        if self.closing { return; }
        let Some(edit) = edit else { return; };
        self.settle_clock();
        if edit.control == Control::Paused {
            self.paused = edit.value > 0.5;
        }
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
        if !self.ui_store_ready || self.ui_store.disabled() || self.error.is_some() { return; }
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
        self.content_glass.borrow_mut().retire();
        if self.error.is_none() { eprintln!("[pion-native] graphics stopped: {error}"); self.error = Some(error); }
    }
    fn collect_content_glass(&self, window: &Window) -> bool {
        !self.preferences.forced_colors && window.is_visible() && !self.closing && self.error.is_none()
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
    // True only at the end of a complete material frame's overlay phase.
    fn draw(&mut self, frame: &mut UnderlayFrame<'_>) -> Result<bool, String> {
        if self.closing { return Ok(false); }
        if self.gpu_device.is_none() {
            self.gpu_device = Some((*frame.context.device).clone());
            self.gpu_errors = Some(frame.context.errors().clone());
        }
        if self.format.is_none() { self.format = Some(frame.format); }
        if self.gpu_device.as_ref() != Some(frame.context.device.as_ref()) || self.format != Some(frame.format)
            || !self.gpu_errors.as_ref().is_some_and(|errors| Arc::ptr_eq(errors, frame.context.errors())) {
            self.gpu_identity_changed = true;
            return Err("shared GPU identity changed; original resources retained".into());
        }
        if let Some(error) = self.gpu_errors.as_ref().and_then(|errors| errors.completion_error()) {
            return Err(error);
        }
        if let Some(error) = self.gpu_errors.as_ref().and_then(|errors| errors.observe_error(&mut self.error_generation)) {
            return Err(error);
        }
        if frame.phase == FramePhase::Underlay && self.renderer.is_none() && self.error.is_none() {
            self.build_first_underlay(frame)?;
        }
        if !self.reported_frame && (self.renderer.is_none() || self.error.is_some()) {
            if frame.phase == FramePhase::Underlay { clear_frame(frame); }
            return Ok(false);
        }
        if frame.phase == FramePhase::Underlay || !self.static_wallpaper { self.settle_clock(); }
        if let Some(error) = &self.error { return Err(error.clone()); }
        let moving = self.moving();
        let renderer = self.renderer.as_mut().expect("initialized material renderer");
        debug_assert!(renderer.uses_device(frame.context.device.as_ref()));
        if frame.phase == FramePhase::Underlay {
            let glyph_feedback = self.active && !self.closing && !self.panel.is_open();
            let held_title = if glyph_feedback && !self.oneiron { self.topbar.borrow().held_title } else { None };
            let sender_glow = if glyph_feedback && !self.composer_hidden { self.chat_frame.borrow().sender_glow } else { None };
            *frame.text_outline = native_text_outline(self.scale, self.preferences.forced_colors, held_title, sender_glow);
            renderer.set_oneiron_ui(self.oneiron)?;
            let inputs = &mut self.layout_inputs;
            if inputs.size != Some(frame.size) {
                renderer.resize(frame.size.0, frame.size.1)?;
                // Renderer clears transient glass descriptors on resize, even if logical bounds match.
                *inputs = LayoutInputs { size: Some(frame.size), ..Default::default() };
            }
            if let Some(svg) = &mut self.svg && let Some((seconds, frame)) = svg.pending.take() {
                renderer.update_svg_background(frame.width, frame.height, &frame.rgba)?;
                svg.uploaded = seconds;
            }
            if let Some(media) = self.pending_video.take() && !self.preferences.forced_colors {
                renderer.update_media_background(media.source, media.sequence, media.width, media.height, &media.rgba)?;
                self.video_has_frame = true;
                if self.video_frame_reports < 2 {
                    eprintln!("[pion-native] video source={} frame={} pts={:.6} accepted for background/rear plane", media.source, media.sequence, media.pts_seconds);
                    self.video_frame_reports += 1;
                }
            }
            // Match GPUI's logical-to-physical mapping exactly, including fractional DPI.
            let viewport = [frame.size.0 as f32 / self.scale, frame.size.1 as f32 / self.scale];
            if self.preferences.forced_colors || self.video.is_none() || self.video_has_frame {
                let measured = self.bounds.borrow().filter(|m| !self.composer_hidden && m.bounds.size.width > px(0.) && m.bounds.size.height > px(0.));
                let composer = measured.map(|m| GlassSurface {
                    x: m.bounds.origin.x.into(), y: m.bounds.origin.y.into(),
                    width: m.bounds.size.width.into(), height: m.bounds.size.height.into(),
                    viewport_width: viewport[0], viewport_height: viewport[1], corner_radius: m.corner_radius,
                });
                let control = self.attachment.borrow();
                let ui_material = measured.filter(|_| !self.oneiron).and(control.geometry).map_or(UiMaterialSnapshot::default(), |geometry| {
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
                // Every route uses the measured topbar as the same 3003 base plate.
                // Only explicit media registers the measured rail as 3002.
                let rail = if self.oneiron { None } else { self.sidebar_glass.get().map(normalize) };
                let slabs = [composer, rail, topbar.glass.map(normalize)];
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
                let overlays = [self.project_glass.get(), self.media_glass.get(), self.session_menu_glass.get()];
                let popup = if Renderer::FOREGROUND_TRANSCRIPT_OPTICS && self.oneiron && !self.preferences.forced_colors
                    && !self.panel.is_open() && self.active && !self.closing {
                    single_popup(overlays)
                } else { None };
                // Geometry keeps its foreground depth even when replay has no
                // sole admitted owner. Each face occupies one of the same 64 slots.
                let overlays_front = foreground_faces(self.selected_session_glass.get(), overlays);
                let legacy_front_count = overlays_front.iter().filter(|(surface, _)| surface.is_some()).count();
                let cards = self.session_card_glass.borrow();
                let bottom = self.history_bottom_glass.get();
                let controls = dividers.iter().flatten().count() + usize::from(bottom.is_some());
                let content = self.content_glass.borrow();
                let layers = if self.preferences.forced_colors { &[][..] } else { content.surfaces.as_slice() };
                let bases = layers.iter().filter_map(|&(face, level)| level.depth().is_none().then_some(face));
                let base_count = bases.clone().count();
                let budget = glass_budget(legacy_front_count + controls, chat.history_marks.len(),
                    if self.oneiron { cards.len() } else { 0 }, chat.glass.len(), base_count, layers.len() - base_count);
                let normalize_patch = |p: ChatGlassSurface| ChatGlassSurface { surface: normalize(p.surface), ..p };
                let (normal_front, transcript) = layout_foreground(layers, budget.raised, overlays_front);
                // Both kinds consume the shared Raised budget; only normal_front ends in the popup suffix.
                let popup = popup.map(|face| (face, legacy_front_count + budget.raised));
                let normalize_front = |(face, z, body)| (normalize_patch(face), z, body);
                LayoutGlass::sync_scoped(&mut inputs.chat, bases.take(budget.bases)
                    .chain(chat.glass.iter().take(budget.bubbles).copied())
                    .chain(chat.history_marks.iter().take(budget.marks).chain(dividers.iter().flatten()).chain(bottom.iter()).copied())
                    .map(normalize_patch), normal_front.map(normalize_front),
                    cards.iter().take(budget.cards).copied().map(normalize_patch), transcript.map(normalize_front),
                    |patches, front, cards, transcript| renderer.set_oneiron_layout_glass_body_scoped(patches, front, cards, transcript))?;
                // One ordered replacement per viewport, from all admitted hosts.
                let close = self.dock_close_lights.get();
                let forced = self.preferences.forced_colors;
                let composer_active = renderer.oneiron_composer_active();
                let corners = measured.filter(|m| m.corner_gain > 0. && composer_active && !forced && self.active && !self.panel.is_open())
                    .into_iter().flat_map(|m| crate::controls::orange_corner_lights(m.bounds, px(m.corner_radius), m.clip,
                        size(px(viewport[0]), px(viewport[1])), 12_640, m.corner_gain));
                let lamps_changed = sync_layout_list(&mut inputs.lights, topbar.lights.iter().chain(&sidebar.lights)
                    .chain(&chat.status_lights).chain(&chat.history_mark_lights).chain(close.iter().flatten()).map(|light| UiLight { viewport, ..*light })
                    .chain(corners), |lights| renderer.set_ui_lights(lights))?;
                // Query dirty state after all producer updates. Renderer owns optical,
                // display, and capture invalidation; a moving lamp is still dirty.
                let source = popup.and_then(|(popup, expected_front_count)| {
                    let bounds = popup_replay_bounds(popup)?;
                    // Resolve the actual guide ID after renderer clipping/packing.
                    // Count both kinds of submitted Raised faces and the legacy
                    // suffix. Any renderer cull still makes ownership ambiguous.
                    let id = renderer.foreground_transcript_owner(expected_front_count)?;
                    frame.set_foreground_glass(bounds, self.scale, id,
                        |bytes| renderer.admits_foreground_transcript_source(bytes, id)).map(|rect| (rect, id))
                })
                    .or_else(|| measured.filter(|face| face.over_transcript && composer_active && !forced)
                        .and_then(|face| frame.set_transcript_glass(
                            gpui_wgpu::TranscriptGlass { bounds: face.bounds, chamfer: px(face.corner_radius) },
                            self.scale, |bytes| renderer.admits_transcript_source(bytes)).map(|rect| (rect, 0))));
                let bar_source = topbar.replay_crop.filter(|_| self.oneiron && !forced)
                    .and_then(|bounds| frame.add_topbar_glass(bounds, self.scale,
                        |rect, _| renderer.admits_topbar_transcript_source(rect, source)));
                // Never replay a resolved status-tick cache containing an old transcript.
                let dirty = source.is_some() || bar_source.is_some() || renderer.had_transcript_source() || renderer.needs_frame(moving);
                let cacheable = !dirty && self.static_wallpaper && self.status_animating && !forced
                    && !self.page_animating && !sidebar.animating && !topbar.animating
                    && !control.needs_frame() && !self.panel.is_open()
                    && frame.target.format().block_copy_size(None).is_some_and(|stride|
                        renderer.admits_host_frame_image(u64::from(frame.size.0) * u64::from(frame.size.1) * u64::from(stride)));
                let scale = self.scale;
                let (context, target, view) = (frame.context, frame.target, frame.view);
                let reused = self.underlay.draw(&context.device, &context.queue, target, view, cacheable, dirty,
                    |target, view| if source.is_some() || bar_source.is_some() {
                        renderer.render_into_with_local_replays(moving, &PanelDraw::default(), scale, forced, target, view,
                            source, bar_source, |encoder, source| frame.paint_transcript_source(encoder, source).map_err(|e| format!("{e:#}")))?;
                        let (hdr, guide, reflected) = renderer.transcript_planes().ok_or("missing accepted replay optics")?;
                        frame.finish_transcript_glass(hdr, guide, reflected);
                        Ok(())
                    } else {
                        renderer.render_into(moving, &PanelDraw::default(), scale, forced, target, view)
                    })?;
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
                clear_frame(frame);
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
            if let Some(svg) = &mut self.svg && svg.uploaded > 0.0 && !svg.reported {
                svg.reported = true;
                eprintln!("[pion-native] animated SVG frame submitted for background and glass at {:.3}s", svg.uploaded);
            }
            // A hidden video is not part of the complete high-contrast scene.
            // In ordinary colors, a video placeholder still cannot admit the workspace.
            return Ok(self.preferences.forced_colors || self.video.is_none() || self.video_has_frame);
        }
        Ok(false)
    }
    fn needs_non_status_frame(&self) -> bool {
        !self.closing && !self.preferences.forced_colors && self.error.is_none()
            && (self.page_animating || self.topbar.borrow().animating || self.sidebar.borrow().animating || self.panel.motion_animating() || self.attachment.borrow().needs_frame() || self.pending_video.is_some() || self.moving() || ((self.video.is_none() || self.video_has_frame) && self.renderer.as_ref().is_some_and(|r| r.needs_frame(false))))
    }
}

fn clear_frame(frame: &UnderlayFrame<'_>) {
    let mut encoder = frame.context.device.create_command_encoder(&Default::default());
    { let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: frame.view, depth_slice: None,
            resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
        ..Default::default()
    }); }
    frame.context.queue.submit(Some(encoder.finish()));
}

fn native_text_outline(scale: f32, forced_colors: bool, held_title: Option<HeldTitle>, sender_glow: Option<SenderGlow>) -> Option<TextOutline> {
    // Both scopes only affect atlas glyphs. The sender measurement is already
    // snapped to physical pixels to match its glyph clip.
    (!forced_colors).then(|| TextOutline {
        radius: scale,
        sender_glow,
        title_glow: held_title.map(|title| {
            let rim = gpui::rgb(pion_raytrace_lab::ui_material::UI_BLUE_SRGB);
            TitleGlow { bounds: title.bounds.map(|edge| edge * scale), strength: title.strength,
                color: [rim.r, rim.g, rim.b] }
        }),
    })
}

const WORKSPACE_KEYS: &str = "PionGlassWorkspace";
const TAB_KEYS: &str = "PionGlassTabKeys";

pub(super) fn workspace_tab_bindings() -> Vec<gpui::KeyBinding> {
    ["tab", "shift-tab"].into_iter().flat_map(|key| {
        // GPUI resolves bindings before raw capture. Suppress Root focus
        // traversal, leaving Input's deeper Tab bindings intact and the
        // terminal grid's raw Tab handlers reachable.
        [TAB_KEYS, "PionTerminal"].map(|context| {
            gpui::KeyBinding::new(key, gpui::NoAction, Some(context))
        })
    }).chain([TAB_KEYS, "PionGlassTabKeys > Input"].map(|context| {
        gpui::KeyBinding::new("ctrl-tab", gpui::NoAction, Some(context))
    })).chain(std::iter::once(gpui::KeyBinding::new(
        "ctrl-tab", gpui::NoAction, Some("PionProjectSearch > Input"),
    ))).chain(["up", "down", "enter", "tab", "escape"].into_iter().map(|key| {
        // The measured command popup adds this ancestor only to a live editor.
        gpui::KeyBinding::new(key, gpui::NoAction, Some("PionSlashActive > Input"))
    })).chain(["escape", "tab", "shift-tab"].into_iter().flat_map(|key| {
        [crate::backend_interactions::MODEL_KEYS, "PionModelDrawer > Input"].map(|context|
            gpui::KeyBinding::new(key, gpui::NoAction, Some(context)))
    })).collect()
}

pub(super) fn workspace_tab_press(stroke: &gpui::Keystroke, window: &Window) -> bool {
    let mods = stroke.modifiers;
    stroke.key == "tab" && !mods.control && !mods.alt && !mods.platform && !mods.function
        && !window.context_stack().iter().any(|c| c.contains("Input") || c.contains("PionTerminal"))
}

pub(super) fn dispatch_topbar_shortcut(owner: &Entity<TopbarView>, event: &KeyDownEvent, tab: bool, blocked: bool,
    window: &mut Window, cx: &mut App,
) {
    let handled = owner.update(cx, |view, cx| {
        view.set_input_guard(blocked, window, cx);
        !blocked && view.shortcut(event, window, cx)
    });
    // Own admitted Tab packets, including repeat/blocked ones; do not let
    // them fall through to a second navigation or GPUI focus traversal.
    if handled || tab {
        window.prevent_default();
        cx.stop_propagation();
    }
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
    panel_search_focus: Option<(ModelSearch, FocusHandle)>,
    divider_focus: BTreeMap<u8, FocusHandle>,
    divider_grab: Option<DividerGrab>,
    close_press: Option<(TabId, u64, Point<Pixels>)>,
    settings_open: bool,
    oneiron_home: bool,
    oneiron_recents: oneiron_home::Recents,
    context_page: Option<Destination>,
    slash_auth_provider: Option<Option<String>>,
    context_scope: Option<crate::business_wire::BusinessScope>,
    project_modal: Option<project_picker::ProjectModal>,
    history_bottom_hover: Option<((u64, u64), pion_ui::animation::ScalarTransition)>,
    backend: Option<backend_workspace::Workspace>,
    #[cfg(target_os = "linux")]
    clipboard_read: Option<gpui::Task<()>>,
    media_dialog: Option<Entity<MediaDialog<Selection>>>,
}

// The focus handle identifies the mounted input even if the same opening was remounted.
fn restore_f12_search_focus(panel_focus: &FocusHandle, saved: &mut Option<(ModelSearch, FocusHandle)>,
    window: &mut Window, cx: &mut App, current: impl FnOnce(&Window, &App) -> Option<(ModelSearch, FocusHandle)>,
) {
    if let Some(search) = saved.take() && panel_focus.is_focused(window) && current(window, cx).as_ref() == Some(&search) {
        window.focus(&search.1, cx);
    }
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
            root.topbar != *owner || root.topbar_navigation_blocked(window, cx, admit)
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

    pub(crate) fn session_card_glass(owner: &Entity<SidebarView>, window: &Window, cx: &App)
        -> Option<Rc<RefCell<Vec<ChatGlassSurface>>>> {
        let root = Self::for_window(window, cx)?;
        let root = root.read(cx);
        (root.sidebar == *owner).then(|| root.graphics.borrow().session_card_glass.clone())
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
        if self.context_page.is_some() || self.project_modal.is_some() || self.sidebar.read(cx).project_dialog_open() || self.media_dialog_open(cx)
            || self.workbench_child_open(cx) || gpui_base::active_focus_trap(window, cx).is_some() { return false; }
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

    fn workspace_tab_scope(&self, window: &Window, cx: &App) -> bool {
        // Workspace cycling belongs to shell/topbar focus. Page controls keep
        // normal traversal; Tab from Settings enters its page controls.
        let bar = self.topbar.read(cx);
        (window.focused(cx).is_none() || self.panel_focus.is_focused(window) || bar.owns_navigation_focus(window))
            && (!self.settings_open || !bar.settings_button_focused(window))
    }

    fn tab_input_blocked(&mut self, window: &mut Window, cx: &mut Context<Self>, admit: bool) -> bool {
        self.graphics.borrow().closing || self.context_page.is_some() || !window.is_visible() || !window.is_window_active()
            || self.project_modal.is_some() || self.sidebar.read(cx).project_dialog_open() || self.media_dialog_open(cx)
            || self.workbench_child_open(cx) || cx.has_active_drag() || gpui_base::active_focus_trap(window, cx).is_some()
            || self.sidebar.update(cx, |v,cx| v.project_composing(window,cx,admit))
            || self.content.update(cx, |v,cx| v.navigation_blocked(window,cx,admit))
    }

    fn topbar_navigation_blocked(&mut self, window: &mut Window, cx: &mut Context<Self>, admit: bool) -> bool {
        self.graphics.borrow().panel.is_open() || self.dock.resizing() || self.sidebar.read(cx).row_menu_open()
            || self.graphics.borrow().sidebar.borrow().request_chat.is_some()
            || self.tab_input_blocked(window, cx, admit)
            || self.terminal.update(cx, |pane, cx| gpui::EntityInputHandler::marked_text_range(pane, window, cx).is_some())
    }

    /// Settings is a body projection. All topbar activations commit through
    /// this one action, after the initiating listener releases the strip.
    fn navigate_topbar(&mut self, owner: &Entity<TopbarView>, nav: OneironNav, window: &mut Window, cx: &mut Context<Self>) {
        if self.topbar != *owner || self.topbar_navigation_blocked(window, cx, false) { return; }
        let oneiron = self.graphics.borrow().oneiron;
        if !oneiron && matches!(nav, OneironNav::Home | OneironNav::Bot) { return; }
        if nav == OneironNav::Settings {
            self.set_settings_page(!self.settings_open, window, cx);
        } else {
            let tab = match nav {
                OneironNav::Home | OneironNav::Bot => TabId::Chat,
                OneironNav::Tab(tab) => tab,
                OneironNav::Settings => unreachable!(),
            };
            if oneiron && matches!(nav, OneironNav::Bot | OneironNav::Tab(TabId::Chat)) {
                let bot = nav == OneironNav::Bot;
                if !self.sidebar.update(cx, |view, cx| view.set_navigation_bot_target(bot, window, cx)) { return; }
            }
            self.set_settings_page(false, window, cx);
            self.oneiron_home = nav == OneironNav::Home;
            self.topbar.update(cx, |view, cx| view.select(tab, window, cx));
            self.sync_chat_page(window, cx);
        }
        self.topbar.update(cx, |view, cx| view.focus_navigation(nav, window, cx));
        cx.notify();
        window.refresh();
    }

    fn set_settings_page(&mut self, settings: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open == settings { return; }
        self.settings_open = settings;
        self.sidebar.update(cx, |view, cx| view.set_settings(settings, window, cx));
        if settings { self.graphics.borrow().sidebar.borrow_mut().section = 0; }
        else if self.panel_focus.contains_focused(window, cx) && !self.topbar.read(cx).owns_navigation_focus(window) { window.blur(cx); }
        cx.notify();
    }

    fn pane_visible_under_context(&self, tab: TabId, window: &Window) -> bool {
        let graphics = self.graphics.borrow();
        window.is_visible() && !self.settings_open && !graphics.closing && graphics.renderer.is_some() && graphics.error.is_none()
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
        if self.settings_open || self.graphics.borrow().panel.is_open() || self.dock.resizing()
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
            backend.request_sidebar_draft(&intent.route, &self.content, window, cx);
            self.oneiron_home = false;
            self.sync_chat_page(window, cx);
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
        self.graphics.borrow().sidebar.borrow().request_chat.is_none() && self.selection_overlay_clear(window, cx)
    }

    // Modal, picker, drag and window ownership gate deferred clicks and ACKs.
    fn selection_overlay_clear(&self, window: &Window, cx: &App) -> bool {
        window.is_visible() && window.is_window_active() && !self.dock.resizing() && self.project_modal.is_none()
            && !cx.has_active_drag() && !self.sidebar.read(cx).project_dialog_open() && !self.media_dialog_open(cx)
            && gpui_base::active_focus_trap(window, cx).is_none() && {
                let g = self.graphics.borrow();
                let picker = g.picker.borrow();
                !g.closing && !g.panel.is_open() && !picker.is_busy() && !picker.closing()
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
        if !exposed && terminal_has_workspace_focus(&self.panel_focus, window, cx) {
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

    fn open_sidebar_organizer(&mut self, intent: &crate::sidebar::organizer::OrganizerIntent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use crate::sidebar::organizer::OrganizerPage;
        let Some(view) = self.backend.as_ref().filter(|backend| backend.admits_sidebar_organizer(intent))
            .and_then(|backend| backend.workbench()).cloned() else { return false; };
        if !self.set_context_page(Some(Destination::Organizer), window, cx) { return false; }
        view.update(cx, |view, cx| match (intent.page, intent.path.as_deref(), intent.row.as_ref()) {
            (OrganizerPage::SelectedSession, Some(_), Some(row)) => view.open_row_organizer(row, window, cx),
            (OrganizerPage::Archive, None, None) => view.open_archive(cx),
            (OrganizerPage::NewFolder, None, None) => view.focus_folder_name(window, cx),
            (OrganizerPage::SelectedSession, Some(path), None) => view.select_organizer_session(path, cx),
            _ => {},
        });
        true
    }

    fn session_menu_exposed(&self, window: &Window, cx: &App) -> bool {
        !self.settings_open && self.context_page.is_none() && self.backend_visible(window, cx)
            && self.workbench_overlay_clear(window, cx) && !self.workbench_child_open(cx)
            && !self.sidebar.read(cx).row_menu_open()
    }

    fn start_session_menu(&mut self, intent: &crate::sidebar::organizer::SessionMenuIntent, window: &mut Window, cx: &mut Context<Self>) {
        let background_discard = intent.operation == crate::sidebar::organizer::SessionMenuOperation::DiscardLocalDraft
            && self.backend.as_ref().is_some_and(|backend| backend.is_background_draft_discard(intent));
        let exposed = self.session_menu_exposed(window, cx)
            && (background_discard || (!self.sidebar.update(cx, |view, cx| view.project_composing(window, cx, true))
                && self.content.update(cx, |view, cx| view.can_open_settings(window, cx))));
        if let Some(backend) = &mut self.backend {
            backend.start_session_menu(intent, exposed, &self.content, window, cx);
        }
        self.finish_session_menu(exposed, window, cx);
        cx.notify();
    }

    fn finish_session_menu(&mut self, exposed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(backend) = &mut self.backend else { return; };
        let pending = backend.session_menu_pending();
        let organizer = backend.take_session_menu_organizer(exposed);
        if pending && !backend.session_menu_pending() { cx.notify(); }
        if let Some(intent) = organizer && !self.open_sidebar_organizer(&intent, window, cx) {
            if let Some(backend) = &mut self.backend { backend.session_menu_not_sent(); }
        }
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
            && self.graphics.borrow().sidebar.borrow().request_chat.is_none()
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
        let graphics = self.graphics.borrow();
        // The status drawer, including slash completion, belongs to the
        // floating Composer and contributes its single measured silhouette.
        let composer_top = graphics.bounds.borrow().as_ref().map(|composer| composer.bounds.top());
        let slot = history_bottom_style::slot(offer.clip, composer_top, None);
        let now = graphics.started.elapsed().as_secs_f64();
        let forced = graphics.preferences.forced_colors;
        let immediate = graphics.preferences.reduced_motion || forced;
        let glass = graphics.history_bottom_glass.clone();
        drop(graphics);
        let Some(slot) = slot else {
            self.history_bottom_hover = None;
            return None;
        };
        let scope = (offer.selection, offer.gesture.scope);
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
            .capture_any_mouse_down(|event: &MouseDownEvent, window, _| {
                // Preserve the editor's caret and IME preedit on pointer
                // activation. Keyboard focus still uses the Button's default path.
                if event.button == MouseButton::Left { window.prevent_default(); }
            })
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
        control.prepaint_as_root(slot.origin, gpui::size(Definite(slot.size.width), Definite(slot.size.height)), window, cx);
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
        !self.settings_open && !self.graphics.borrow().panel.is_open() && !self.tab_input_blocked(window,cx,admit)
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
        if self.topbar.read(cx).selected_tab() != next {
            self.topbar.update(cx, |view, cx| view.select(next, window, cx));
        }
        self.sync_chat_page(window, cx);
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
        if self.settings_open || self.graphics.borrow().panel.is_open() || self.dock.resizing()
            || self.graphics.borrow().sidebar.borrow().settings_request == Some(true)
            || self.tab_input_blocked(window, cx, true) { return; }
        // Sidebar owns the Settings-flight exclusion and flips the latest chat target.
        if self.sidebar.update(cx, |view, cx| view.toggle_chat_mode(window, cx)) {
            self.oneiron_home = false;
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

    fn set_f12_content_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.content.update(cx, |view, cx| view.set_panel_open(open, window, cx));
        if open { window.focus(&self.panel_focus, cx); }
        else {
            let allowed = self.backend_input_allowed(window, cx);
            restore_f12_search_focus(&self.panel_focus, &mut self.panel_search_focus, window, cx,
                |window, cx| allowed.then(|| self.content.read(cx).model_search_focus(window, cx)).flatten());
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar.read(cx).row_menu_open()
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
            let opening = {
                let graphics = self.graphics.borrow();
                if event.is_held || graphics.closing { return; }
                !graphics.panel.is_open()
            };
            if opening {
                self.panel_search_focus = self.content.read(cx).model_search_focus(window, cx)
                    .filter(|(_, focus)| focus.is_focused(window));
            }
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
            self.set_f12_content_open(open, window, cx);
            cx.stop_propagation(); cx.notify(); return;
        }
        let mut g = self.graphics.borrow_mut();
        if !g.panel.is_open() {
            if gpui_base::active_focus_trap(window, cx).is_some() { return; }
            drop(g);
            if self.settings_open && key == "escape" && !mods.modified() && !mods.shift && !mods.function && !event.prefer_character_input {
                if !self.topbar_navigation_blocked(window, cx, !event.is_held) {
                    window.prevent_default();
                    cx.stop_propagation();
                    if !event.is_held { self.set_settings_page(false, window, cx); }
                }
                return;
            }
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
            if self.content.update(cx, |view, cx| view.model_search_key(event, window, cx)) { return; }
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
                    self.sync_chat_page(window, cx);
                    cx.stop_propagation(); cx.notify(); window.refresh(); return;
                }
            }
            if event.prefer_character_input || !self.owns_tab_keys(window, cx) { return; }
            let tab = workspace_tab_press(&event.keystroke, window)
                && !self.content.read(cx).owns_text_focus(window, cx)
                && self.workspace_tab_scope(window, cx);
            let digit = mods.control && !mods.shift && !mods.alt && !mods.platform && !mods.function
                && matches!(key.as_bytes(), [b'1'..=b'9']);
            let escape = key == "escape" && !mods.modified() && !mods.shift && !mods.function;
            if !(tab || digit || escape) { return; }
            // Check the live marked range and latched preedit before any
            // shortcut can cancel a press, switch pages, or move focus.
            let blocked = self.topbar_navigation_blocked(window, cx, !event.is_held);
            dispatch_topbar_shortcut(&self.topbar, event, tab, blocked, window, cx);
            return;
        }
        cx.stop_propagation();
        if mods.control || mods.alt || mods.platform || mods.function { return; }
        if key == "escape" {
            if event.is_held { return; }
            if g.panel.is_dragging() { g.cancel_panel(); }
            else {
                let edit = g.panel.toggle(); g.apply(edit); drop(g);
                self.set_f12_content_open(false, window, cx);
            }
            cx.notify(); return;
        }
        let action = match key {
            "tab" => PanelKey::Tab, "left" => PanelKey::Left, "right" => PanelKey::Right,
            "up" => PanelKey::Up, "down" => PanelKey::Down, "home" => PanelKey::Home,
            "end" => PanelKey::End, "delete" => PanelKey::Delete,
            "enter" | "space" => PanelKey::Activate, _ => return,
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
            let blocked = self.topbar_navigation_blocked(window, cx, hits_tab && event.button == MouseButton::Left);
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
// Measure the actual flex slot occupied by the media sidebar. Its original
// full-height rail meets the 3003 content-column bar at its right edge.
// The renderer decides contact from the two bounds; nothing is extended here.
fn media_sidebar(sidebar: impl IntoElement, glass: Rc<Cell<Option<GlassSurface>>>) -> gpui::Div {
    let measurement = canvas(move |bounds, window, _| {
        let viewport = window.viewport_size();
        glass.set((window.is_visible() && bounds.size.width > px(0.) && bounds.size.height > px(0.))
            .then(|| GlassSurface {
                x: bounds.origin.x.into(), y: bounds.origin.y.into(),
                width: bounds.size.width.into(), height: bounds.size.height.into(),
                viewport_width: viewport.width.into(), viewport_height: viewport.height.into(),
                corner_radius: 0.,
            }));
    }, |_, _, _, _| {}).absolute().inset_0().size_full();
    div().relative().flex().h_full().flex_shrink_0().child(measurement).child(sidebar)
}

impl Render for RootView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        {
            let g = self.graphics.borrow();
            g.sidebar_glass.set(None);
            // A retiring window must not cause GPUI atlas allocation or new material work.
            if g.closing { return div().size_full().into_any_element(); }
            if !g.reported_frame {
                if let Some(error) = &g.error {
                    let detail: String = error.lines().next().unwrap_or_default().chars().take(160).collect();
                    let error_view = div().id("graphics-startup").size_full().px_6().py_6().text_color(rgb(0xffffff))
                        .child(format!("图形启动失败：{detail}（详情见启动日志）"));
                    return content_glass::collect(error_view, g.content_glass.clone(), false).into_any_element();
                }
                if g.renderer.is_none() {
                    // GPUI can fail before the first complete overlay reaches its present hook.
                    let owner = Rc::downgrade(&self.graphics);
                    window.on_next_frame(move |_, cx| {
                        let Some(owner) = owner.upgrade() else { return; };
                        let error = owner.borrow().registration_error.as_ref().and_then(|error| error.borrow().clone());
                        if let Some(error) = error {
                            owner.borrow_mut().fail(error);
                            shutdown::request(&owner, &cx.to_async());
                        }
                    });
                }
            }
        }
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
                self.set_settings_page(settings, window, cx);
                entered = settings;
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
        let oneiron = self.graphics.borrow().oneiron;
        let dialog = self.sidebar.update(cx, |view, cx| {
            view.set_shell_style(oneiron, if oneiron { crate::topbar::TOPBAR_HEIGHT } else { 0. }, cx);
            view.advance(window, reduced, open, marks_blocked, cx);
            project_glass.set(None);
            view.project_dialog(&project_glass, window, cx)
        });
        let picker_overlay = self.project_picker_overlay(window, cx);
        if dialog.is_some() || picker_overlay.is_some() { self.content.update(cx, |view, cx| view.dismiss_slash(window, cx)); }
        let blocked = open || media_open || project_picker_open || self.tab_input_blocked(window, cx, false);
        self.dock.enabled(!blocked && !self.settings_open);
        let chat_request = sidebar.borrow_mut().request_chat.take();
        let chat_requested = chat_request.is_some();
        let pending_jump = sidebar.borrow_mut().pending_jump.take().filter(|jump|
            !blocked && !marks_blocked && self.backend.as_ref().is_some_and(|backend|
                !backend.catalog_navigation_pending() && backend.admits_pending_jump(jump, cx)));
        let footer_selecting = pending_jump.is_some();
        if (chat_requested && !blocked && !self.settings_open) || footer_selecting { self.oneiron_home = false; }
        let window_chrome = (self.backend.is_some() && self.context_page.is_none())
            .then(|| self.window_control_allowed(window, cx));
        self.topbar.update(cx, |view, cx| {
            view.set_window_chrome(window_chrome, cx);
            view.set_input_guard(blocked, window, cx);
            if (chat_requested && !blocked && !self.settings_open) || footer_selecting { view.select(TabId::Chat,window,cx); }
            view.advance(window, reduced, open, self.settings_open, cx);
        });
        let tab_keys = !self.sidebar.read(cx).row_menu_open()
            && (open || self.owns_tab_keys(window, cx) && self.workspace_tab_scope(window, cx));
        let title = crate::sidebar::section_title(sidebar.borrow().section);
        let bot_target = self.sidebar.read(cx).bot_target();
        if !self.settings_open && self.topbar.read(cx).selected_tab() != TabId::Chat {
            self.oneiron_home = false;
        }
        let home = oneiron && self.oneiron_home && !self.settings_open && self.context_page.is_none();
        let landing = home && self.dock.projection().dividers().is_empty();
        self.topbar.update(cx, |view, cx| view.set_oneiron(oneiron, home, bot_target, cx));
        self.content.update(cx, |view, cx| view.set_oneiron(oneiron, home, window, cx));
        let backend_visible = self.backend_visible(window, cx);
        let owner_visible = self.backend_owner_visible(window, cx);
        let sidebar_exposed = backend_visible && !blocked && !marks_blocked && self.selection_overlay_clear(window, cx);
        if let Some(backend) = &mut self.backend {
            backend.set_active(owner_visible, cx);
            if let Some(jump) = pending_jump.filter(|jump| backend_visible && backend.admits_pending_jump(jump, cx)) {
                backend.request_pending_jump(jump, cx);
            } else if let Some(request) = chat_request {
                let exposed = if backend.sidebar_open_needs_handoff() { sidebar_exposed }
                    else { !blocked && backend_visible && (request.catalog.is_none() || !marks_blocked) };
                backend.request_sidebar_session(request.catalog, request.route.as_deref(), exposed, &self.content, window, cx);
            }
            backend.drain_sidebar_session(sidebar_exposed, &self.content, window, cx);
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
        // A row menu owns its own focus and captured target. Tab/editor gates
        // stay with navigation; structural overlays still retire the menu.
        let menu_blocked = open || media_open || project_picker_open || marks_blocked || !backend_visible
            || self.context_page.is_some() || self.graphics.borrow().closing || chat_requested || footer_selecting;
        let session_menu_glass = self.graphics.borrow().session_menu_glass.clone();
        session_menu_glass.set(None);
        let row_menu = self.sidebar.update(cx, |view, cx| view.row_menu_overlay(menu_blocked, &session_menu_glass, window, cx));
        if row_menu.is_some() { self.content.update(cx, |view, cx| view.dismiss_slash(window, cx)); }
        self.sync_chat_page(window, cx);
        let auth_visible = self.auth_surface_visible(window, cx);
        if let Some(backend) = &mut self.backend {
            backend.set_auth_surface(auth_visible, cx);
            if auth_visible && let Some(provider) = slash_auth {
                backend.open_slash_auth(provider.as_deref(), cx);
            }
            let forced = self.graphics.borrow().preferences.forced_colors;
            backend.auth_panel().update(cx, |panel, cx| panel.set_forced_colors(forced, cx));
            backend.project_auth(cx);
            if !bot_target {
                let route = backend.chat_route().unwrap_or_default().to_owned();
                backend.project_chat(&self.content, &route, cx);
            }
            if !backend_visible {
                self.content.update(cx, |view, _| view.retire_history_images(window));
            }
        }
        self.sync_inline_references(false, window, cx);
        let media_visible = self.backend_media_visible(window, cx);
        let forced = self.graphics.borrow().preferences.forced_colors;
        let media_glass = self.graphics.borrow().media_glass.clone();
        media_glass.set(None);
        let media_overlay = self.media_dialog.as_ref().and_then(|dialog| dialog.update(cx, |view, cx| {
            view.set_appearance(forced, reduced, cx);
            if !media_visible { view.retire(window, cx); }
            view.render_overlay(window, cx)
        }));
        let terminal_input = !blocked && window.is_window_active() && !cx.has_active_drag()
            && gpui_base::active_focus_trap(window, cx).is_none();
        self.sync_terminal_surface(terminal_input, window, cx);
        let settings_body = self.settings_destination().and_then(|_| self.backend.as_ref()?.workbench()).cloned();
        let reserve = px(crate::topbar::TOPBAR_HEIGHT);
        let single_chat = matches!(self.dock.projection().panels().as_slice(), [(TabId::Chat, _)]);
        let topbar_inset = if oneiron && !forced && !home && self.context_page.is_none()
            && window.viewport_size().height > reserve && (self.settings_open || single_chat && !bot_target)
        { reserve } else { px(0.) };
        // The content owner can use topbar_inset as scrollable leading space.
        // The actual viewport extends through that space to the window top.
        // Editor preedit can block workspace navigation while the editor still owns the light.
        let corner_blocked = marks_blocked || row_menu.is_some() || self.workbench_child_open(cx)
            || !self.dock_page_exposed(TabId::Chat, window);
        let (hidden, page_moving, status_moving) = self.content.update(cx, |view, cx| {
            view.set_topbar_inset(topbar_inset, cx);
            view.set_composer_corner_blocked(corner_blocked, cx);
            view.advance_page(self.settings_open, title, settings_body, window, reduced, open, cx)
        });
        {
            let mut g = self.graphics.borrow_mut();
            g.composer_hidden = hidden;
            g.advance_attachment(window);
            g.page_animating = page_moving;
            g.status_animating = status_moving;
        }
        // Keyboard activation can stay on the same Settings button to close it.
        // Pointer entry and an empty focus still use the existing Settings fallback.
        if self.settings_open && eligible && (window.focused(cx).is_none()
            || entered && !self.topbar.read(cx).settings_button_focused(window)) {
            window.focus(&self.panel_focus, cx);
        } else if eligible && !open { self.route_unfocused_workspace(window, cx); }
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
        let recents = if landing { self.oneiron_recent_panel(!blocked, reduced, forced, window, cx) }
            else { self.oneiron_recents = Default::default(); None };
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
                dock_view::WorkspaceStyle { settings: self.settings_open, forced, visible: window.is_visible(), enabled: !blocked, reduced, now, oneiron, topbar_inset },
                &divider_glass, &close_lights, &mut self.divider_focus, cx);
            div().relative().size_full().flex().flex_col().child(workspace).children(recents)
        };
        // Bot uses the full workspace width; Settings can still mount its own
        // navigation even while the underlying Chat route is Bot.
        let sidebar_mounted = !landing && !self.sidebar.read(cx).hide_for_bots();
        self.sidebar.update(cx, |view, cx| view.set_mounted(sidebar_mounted, window, cx));
        if !sidebar_mounted { self.graphics.borrow().session_card_glass.borrow_mut().clear(); }
        // Put the entire eligible viewport behind 3003, preserving its bottom
        // anchor. Sidebar and titled panes keep the original top reservation.
        let bar = graphics.borrow().topbar.clone();
        let main = ReplayBody { child: main.into_any_element(), bar: bar.clone(), enabled: topbar_inset > px(0.) };
        let row = div().flex().flex_1().min_h_0()
            .when(oneiron && sidebar_mounted, |el| el.child(div().flex_none().h_full().pt(reserve).child(self.sidebar.clone())))
            .child(div().flex_1().min_w_0().h_full()
                .when(oneiron, |el| el.pt(reserve - topbar_inset))
                .child(main));
        // Explicit media keeps its original flow and full-height rail. For
        // Oneiron the same nav Entity paints after the sharp-removal span.
        let surface = div().size_full().flex()
            .when(!oneiron && sidebar_mounted, |el| {
                el.child(media_sidebar(self.sidebar.clone(), graphics.borrow().sidebar_glass.clone()))
            })
            .child(div().flex().flex_col().flex_1().min_w_0().h_full()
                .children((!oneiron).then(|| self.topbar.clone()))
                .child(row));
        let bottom_owner = cx.weak_entity();
        if self.backend.is_none() || home { self.graphics.borrow().history_bottom_glass.set(None); }
        let bottom = (self.backend.is_some() && !home).then(|| canvas(move |_, window, cx| {
            let owner = bottom_owner.clone();
            let root = bottom_owner.upgrade()?;
            // Canvas prepaint follows the conversation subtree, so a resize,
            // composer growth or interaction panel uses the current frame's clip.
            root.update(cx, |this, cx| this.history_bottom_control(window, cx, owner, palette))
        }, |_, control, window, cx| {
            if let Some(mut control) = control { control.paint(window, cx); }
        }).absolute().inset_0().size_full());
        let capture_popup = Renderer::FOREGROUND_TRANSCRIPT_OPTICS && oneiron && !forced && eligible && !open;
        let popup_bounds = [&project_glass, &media_glass, &session_menu_glass];
        let popup_start = capture_popup.then(|| popup_replay_barrier(popup_bounds, bar.clone(), false));
        let popup_end = capture_popup.then(|| popup_replay_barrier(popup_bounds, bar, true));
        let nav = oneiron.then(|| div().absolute().left(px(0.)).right(px(0.)).top(px(0.)).child(self.topbar.clone()));
        let workspace = div().id("glass-workspace").relative().size_full().track_focus(&self.panel_focus);
        // GPUI dispatches key bindings before raw KeyDown capture. Capture the
        // stock Input Paste action (Ctrl+V) upstream of Textarea's handler.
        #[cfg(target_os = "linux")]
        let workspace = workspace.capture_action(cx.listener(Self::composer_paste));
        let workspace = workspace.key_context(if tab_keys { "PionGlassWorkspace PionGlassTabKeys" } else { WORKSPACE_KEYS })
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
            .children(popup_start)
            .child(surface)
            .children(bottom)
            .children(popup_end)
            .children(nav)
            .children(ghost)
            .children(row_menu)
            .children(dialog)
            .children(picker_overlay)
            .children(media_overlay);
        let g = self.graphics.borrow();
        content_glass::collect(workspace, g.content_glass.clone(), g.collect_content_glass(window)).into_any_element()
    }
}

#[derive(Debug, PartialEq, Eq)]
struct GlassBudget { marks: usize, cards: usize, bubbles: usize, bases: usize, raised: usize }

fn glass_budget(fixed: usize, marks: usize, cards: usize, bubbles: usize, bases: usize, raised: usize) -> GlassBudget {
    // The fixed popup/control slots come from bounded arrays and the bottom
    // button. Keep the original history-mark and sidebar-card reservations.
    // Match the renderer and collector limit across all submitted lists.
    let available = content_glass::MAX_LAYERS - fixed;
    let marks = marks.min(available);
    let cards = cards.min(available - marks);
    let content = available - marks - cards;
    // Reserve up to half for Raised detail. Donate unused parent slots back
    // to Raised, but leave room for both Base and ordinary bubbles when possible.
    let parents = (content - raised.min(content / 2)).min(bases.saturating_add(bubbles));
    let bases = bases.min(parents - usize::from(parents > 1 && bubbles > 0));
    let bubbles = bubbles.min(parents - bases);
    let raised = raised.min(content - bases - bubbles);
    GlassBudget { marks, cards, bubbles, bases, raised }
}

fn single_popup<const N: usize>(patches: [Option<ChatGlassSurface>; N]) -> Option<ChatGlassSurface> {
    let mut measured = patches.into_iter().flatten();
    let patch = measured.next()?;
    measured.next().is_none().then_some(patch)
}

fn foreground_faces(selected: Option<ChatGlassSurface>, popups: [Option<ChatGlassSurface>; 3]) -> [(Option<ChatGlassSurface>, f32); 4] {
    let [project, media, menu] = popups;
    [(selected, 0.36), (project, 0.62), (media, 0.62), (menu, 0.62)]
}

fn popup_replay_bounds(patch: ChatGlassSurface) -> Option<Bounds<Pixels>> {
    let s = patch.surface;
    let [l, t, r, b] = patch.clip;
    let (x, y) = (s.x.max(l), s.y.max(t));
    let (w, h) = ((s.x + s.width).min(r) - x, (s.y + s.height).min(b) - y);
    (w > 0. && h > 0.).then(|| Bounds::new(gpui::point(px(x), px(y)), size(px(w), px(h))))
}

fn layout_foreground(layers: &[(ChatGlassSurface, SurfaceLevel)], raised_limit: usize,
    overlays: [(Option<ChatGlassSurface>, f32); 4],
) -> (impl Iterator<Item = (ChatGlassSurface, f32, bool)> + Clone + '_, impl Iterator<Item = (ChatGlassSurface, f32, bool)> + Clone + '_) {
    let raised = layers.iter().enumerate().filter_map(|(i, &(face, level))| level.depth().map(|z| (i, face, z, level)));
    let mut kept = Vec::new();
    let trim = raised_limit > 0 && raised.clone().count() > raised_limit;
    if trim {
        // Prefer larger visible faces to little inline fragments under pressure,
        // but emit the surviving faces in their original prepaint order.
        kept.extend(raised.clone().map(|(i, face, _, _)| (i, popup_replay_bounds(face).map_or(0., |bounds| {
            f32::from(bounds.size.width) * f32::from(bounds.size.height)
        }))));
        kept.select_nth_unstable_by(raised_limit, |(i, area), (j, other)| other.total_cmp(area).then(i.cmp(j)));
        kept.truncate(raised_limit);
        kept.sort_unstable_by_key(|&(i, _)| i);
    }
    let admitted = raised.filter(move |(i, _, _, _)| !trim || kept.binary_search_by_key(i, |&(j, _)| j).is_ok())
        .take(raised_limit);
    // Partition only after shared admission. The renderer packs transcript
    // before normal foreground, so the admitted popup stays the final suffix.
    let normal_front = admitted.clone().filter_map(|(_, face, z, level)| match level {
        SurfaceLevel::Raised => Some((face, z, false)),
        SurfaceLevel::BodyRaised => Some((face, z, true)),
        _ => None,
    }).chain(overlays.into_iter().filter_map(|(face, z)| face.map(|face| (face, z, false))));
    let transcript = admitted.filter_map(|(_, face, z, level)| match level {
        SurfaceLevel::TranscriptRaised => Some((face, z, false)),
        SurfaceLevel::BodyTranscriptRaised => Some((face, z, true)),
        _ => None,
    });
    (normal_front, transcript)
}

struct ReplayBody { child: AnyElement, bar: TopbarState, enabled: bool }

impl IntoElement for ReplayBody { type Element = Self; fn into_element(self) -> Self { self } }
impl gpui::Element for ReplayBody {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        {
            let mut bar = self.bar.borrow_mut();
            bar.replay_crop = None;
            bar.replay_body = self.enabled.then(|| bounds.intersect(&window.content_mask().bounds));
        }
        if self.enabled { content_glass::under_topbar(window, |window| { self.child.prepaint(window, cx); }); }
        else { self.child.prepaint(window, cx); }
    }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        let crop = topbar_replay_bounds(&self.bar.borrow());
        self.bar.borrow_mut().replay_crop = crop;
        if let Some(crop) = crop {
            gpui_wgpu::paint_topbar_glass_body(window, crop, |window| self.child.paint(window, cx));
        } else { self.child.paint(window, cx); }
    }
}

fn topbar_replay_bounds(bar: &TopbarShared) -> Option<Bounds<Pixels>> {
    let body = bar.replay_body?;
    let surface = bar.glass?;
    let edge = px(surface.y + surface.height);
    let (l, t) = (body.left().max(px(surface.x)), body.top().max(px(surface.y)));
    let (r, b) = (body.right().min(px(surface.x + surface.width)), body.bottom().min(edge + px(16.)));
    (t < edge && l < r && t < b).then(|| Bounds::new(gpui::point(l, t), size(r - l, b - t)))
}

fn popup_replay_barrier<const N: usize>(glasses: [&OverlayGlass; N], bar: TopbarState, end: bool) -> impl IntoElement + use<N> {
    let glasses = glasses.map(Rc::clone);
    canvas(|_, _, _| (), move |_, _, window, _| {
        // Prepaint has measured the popup by the time either barrier paints.
        // The opening marker selects the same sole measured popup as optics.
        if let Some(bounds) = single_popup(glasses.each_ref().map(|glass| glass.get())).and_then(popup_replay_bounds) {
            let bounds = topbar_replay_bounds(&bar.borrow()).map_or(bounds, |crop| bounds.union(&crop));
            gpui_wgpu::paint_foreground_glass_barrier(window, bounds, end);
        }
    }).absolute().inset_0().size_full()
}

#[cfg(test)]
mod status_pacing_tests {
    use super::*;

    #[test]
    fn topbar_chrome_and_drag_ghost_paint_after_replay_and_below_popups() {
        let root = include_str!("glass_window.rs");
        let stack = root.split_once(".children(popup_start)").unwrap().1.split_once(".children(media_overlay)").unwrap().0;
        let order = [".children(popup_end)", ".children(nav)", ".children(ghost)", ".children(row_menu)", ".children(dialog)"];
        assert!(order.map(|entry| stack.find(entry).unwrap()).windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn topbar_replay_crops_full_glass_height_and_only_local_donors() {
        let height = crate::topbar::TOPBAR_HEIGHT;
        let glass = GlassSurface { x: 0., y: 0., width: 1280., height,
            viewport_width: 1280., viewport_height: 800., corner_radius: 0. };
        let body = |top, bottom| Bounds::new(gpui::point(px(416.), px(top)), size(px(864.), px(bottom - top)));
        let mut bar = TopbarShared { glass: Some(glass), replay_body: Some(body(0., 800.)), ..Default::default() };
        assert_eq!(topbar_replay_bounds(&bar), Some(body(0., height + 16.)));
        bar.replay_body = Some(body(3.5, height + 2.));
        assert_eq!(topbar_replay_bounds(&bar), bar.replay_body);
        bar.replay_body = Some(body(height, 800.));
        assert!(topbar_replay_bounds(&bar).is_none());
        bar.replay_body = None;
        assert!(topbar_replay_bounds(&bar).is_none());
    }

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

    #[test]
    fn popup_geometry_keeps_foreground_depth_without_a_unique_replay_and_keeps_its_clip() {
        let slash = ChatGlassSurface { surface: GlassSurface {
            x: 20., y: 20., width: 120., height: 78., corner_radius: 16., viewport_width: 256., viewport_height: 160.,
        }, clip: [32.25, 24.5, 160., 110.] };
        let menu = ChatGlassSurface { clip: [0., 0., 128., 160.], ..slash };
        let overlays = [Some(slash), None, None];
        assert_eq!(single_popup(overlays), Some(slash));
        let front = foreground_faces(None, overlays);
        assert_eq!(front.iter().filter(|(face, _)| face.is_some()).count(), 1);
        assert_eq!(front[1], (Some(slash), 0.62));
        let crop = popup_replay_bounds(slash).unwrap();
        assert_eq!((crop.left(), crop.top(), crop.right(), crop.bottom()), (px(32.25), px(24.5), px(140.), px(98.)));
        assert!(popup_replay_bounds(ChatGlassSurface { clip: [140., 0., 256., 160.], ..slash }).is_none());

        let conflict = [Some(slash), None, Some(menu)];
        assert_eq!(single_popup(conflict), None);
        let front = foreground_faces(Some(slash), conflict);
        assert_eq!(front[0], (Some(slash), 0.36));
        assert_eq!(front[1], (Some(slash), 0.62));
        assert_eq!(front[3], (Some(menu), 0.62));
        assert_eq!(front.iter().filter(|(face, _)| face.is_some()).count(), 3);
        // With no popup, the caller can fall through to the Composer source.
        assert_eq!(single_popup([None; 4]), None);
        assert_eq!(single_popup([None, None, None, Some(menu)]), Some(menu));
    }

    #[test]
    fn content_glass_budget_keeps_legacy_reservations_and_room_for_parent_faces() {
        let fixed = 3;
        let budget = glass_budget(fixed, 18, 36, 40, 2, 64);
        assert_eq!(budget, GlassBudget { marks: 18, cards: 36, bubbles: 2, bases: 2, raised: 3 });
        assert_eq!(fixed + budget.marks + budget.cards + budget.bubbles + budget.bases + budget.raised, 64);
        // Empty detail uses the prior ordinary budget; unused parent slots go to detail.
        assert_eq!(glass_budget(fixed, 18, 36, 40, 0, 0).bubbles, 7);
        assert_eq!(glass_budget(fixed, 18, 36, 1, 1, 64).raised, 5);
        assert_eq!(glass_budget(fixed, 64, 64, 1, 1, 64),
            GlassBudget { marks: 61, cards: 0, bubbles: 0, bases: 0, raised: 0 });
    }

    #[test]
    fn submitted_raised_faces_count_toward_replay_without_replacing_the_popup_suffix() {
        let base = ChatGlassSurface { surface: GlassSurface {
            x: 20., y: 20., width: 120., height: 78., corner_radius: 8., viewport_width: 256., viewport_height: 160.,
        }, clip: [0., 0., 256., 160.] };
        let fragment = ChatGlassSurface { clip: [20., 20., 24., 32.], ..base };
        let panel = ChatGlassSurface { clip: [20., 20., 110., 68.], ..base };
        let card = ChatGlassSurface { clip: [20., 20., 132., 83.], ..base };
        let layers = [(fragment, SurfaceLevel::TranscriptRaised), (base, SurfaceLevel::Base),
            (panel, SurfaceLevel::BodyRaised), (card, SurfaceLevel::BodyTranscriptRaised)];
        let legacy = foreground_faces(Some(fragment), [None, Some(base), None]);
        let fixed = legacy.iter().filter(|(face, _)| face.is_some()).count();
        let budget = glass_budget(fixed, 59, 0, 0, 1, 3);
        assert_eq!(budget.raised, 2);
        let mut accepted = None;
        for (layers, limit, expected_normal, expected_transcript) in [
            (&layers[..], budget.raised, &[(panel, 0.36, true), (fragment, 0.36, false), (base, 0.62, false)][..], &[(card, 0.36, true)][..]),
            (&[][..], 0, &[(fragment, 0.36, false), (base, 0.62, false)][..], &[][..]),
        ] {
            let (normal, transcript) = layout_foreground(layers, limit, legacy);
            assert!(LayoutGlass::sync_scoped(&mut accepted, std::iter::empty(), normal, std::iter::empty(), transcript,
                |_, normal, _, transcript| {
                    assert_eq!(normal.len() + transcript.len(), fixed + limit);
                    assert_eq!(normal, expected_normal);
                    assert_eq!(transcript, expected_transcript);
                    assert_eq!(normal.last(), Some(&(base, 0.62, false)), "popup remains the renderer's final foreground slot");
                    Ok(true)
                }).unwrap());
        }
    }

    #[test]
    fn changing_only_raised_scope_invalidates_layout_cache() {
        let patch = ChatGlassSurface { surface: GlassSurface {
            x: 20., y: 20., width: 96., height: 40., corner_radius: 8., viewport_width: 256., viewport_height: 160.,
        }, clip: [0., 0., 256., 160.] };
        let item = [(patch, 0.36, true)];
        let normal_item = [(patch, 0.36, false)];
        let body_item = [(patch, 0.36, true)];
        let mut accepted = None;
        for (normal, transcript, changed) in [
            (&[][..], &[][..], true), (&normal_item[..], &[][..], true), (&body_item[..], &[][..], true), (&[][..], &item[..], true),
            (&[][..], &item[..], false), (&[][..], &[][..], true), (&[][..], &[][..], false),
        ] {
            let mut published = false;
            assert_eq!(LayoutGlass::sync_scoped(&mut accepted, std::iter::empty(), normal.iter().copied(), std::iter::empty(),
                transcript.iter().copied(), |_, n, _, t| {
                    assert_eq!((n, t), (normal, transcript));
                    published = true;
                    Ok(true)
                }).unwrap(), changed);
            assert_eq!(published, changed);
        }
    }

    #[test]
    fn oneiron_card_snapshots_retire_without_disturbing_other_glass() {
        let patch = ChatGlassSurface { surface: GlassSurface {
            x: 20., y: 20., width: 96., height: 40., corner_radius: 0., viewport_width: 256., viewport_height: 160.,
        }, clip: [0., 0., 256., 160.] };
        let moved = ChatGlassSurface { clip: [0., 32., 128., 160.], ..patch };
        let mut accepted = None;
        for (cards, changed) in [(&[patch][..], true), (&[patch][..], false), (&[moved][..], true), (&[][..], true), (&[][..], false)] {
            assert_eq!(LayoutGlass::sync_depth(&mut accepted, [patch].into_iter(), [(moved, 0.62)].into_iter(),
                cards.iter().copied(), |ordinary, front, admitted| {
                    assert_eq!(ordinary, [patch]);
                    assert_eq!(front, [(moved, 0.62)]);
                    assert_eq!(admitted, cards);
                    Ok(true)
                }).unwrap(), changed);
        }
        assert!(accepted.unwrap().cards.is_empty());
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
            if state.closing { return; }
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

fn terminal_has_workspace_focus(workspace: &FocusHandle, window: &Window, cx: &App) -> bool {
    // Focus can already name the editor before GPUI has a rendered dispatch tree.
    // Only a distinct, rendered descendant of the workspace can belong to its terminal pane.
    window.focused(cx).is_some_and(|focus| &focus != workspace && workspace.contains(&focus, window))
        && window.context_stack().iter().any(|context| context.contains(dock_view::TERMINAL_PANE_KEYS))
}

impl RootView {
    fn sync_chat_page(&self, window: &mut Window, cx: &mut App) {
        // Some("") is an unselected workspace, not a diagnostic preview.
        let backend_route = self.backend.as_ref().map(|backend| backend.chat_route().unwrap_or_default());
        sync_chat_page(&self.content, &self.sidebar, &self.dock, backend_route, window, cx);
    }
}

fn sync_chat_page(content: &Entity<MainView>, sidebar: &Entity<SidebarView>, dock: &DockHandle,
    backend_route: Option<&str>, window: &mut Window, cx: &mut App) {
    let sidebar = sidebar.read(cx);
    // A catalog Select can reserve the next revision while the source route
    // still owns the editor. Only the backend's adopted route may replace it.
    let (bot, route) = match backend_route {
        Some(route) if !sidebar.bot_target() => (false, std::borrow::Cow::Borrowed(route)),
        _ => {
            let (bot, route) = sidebar.preview_chat_route();
            (bot, std::borrow::Cow::Owned(route))
        }
    };
    let (tab, height) = dock.chat_context();
    content.update(cx, |view, cx| {
        view.set_pane_height(height, cx);
        view.set_chat_context(bot, &route, tab, window, cx);
    });
}

fn ms(duration: std::time::Duration) -> f64 { duration.as_secs_f64() * 1000. }

struct CloseGuard(Option<Box<dyn FnOnce()>>);
impl Drop for CloseGuard { fn drop(&mut self) { if let Some(close) = self.0.take() { close(); } } }

fn starts_on_oneiron_home(oneiron: bool, configured_workspace: bool) -> bool {
    oneiron && !configured_workspace
}

pub fn run_with_preferences(options: RenderOptions, preferences: Preferences, background: Option<DecodedBackground>, video: Option<VideoConfig>, ui_preferences: Option<PathBuf>, backend: Option<backend_workspace::Startup>, on_close: impl FnOnce() + 'static) -> Result<(), String> {
    let _close = CloseGuard(Some(Box::new(on_close)));
    let configured_workspace = backend.is_some();
    // The development launcher already allowlists PION_FRAME_PROFILE. Its `1`
    // setting remains the separate steady-frame profiler.
    let profile = std::env::var_os("PION_FRAME_PROFILE");
    let startup_probe = (profile.as_deref() == Some(std::ffi::OsStr::new("startup-once"))).then(Instant::now);
    if startup_probe.is_some() && (backend.is_some() || background.is_some() || video.is_some()) {
        return Err("startup-once requires diagnostics without business paths or media".into());
    }
    options.validate()?;
    if background.is_some() && video.is_some() { return Err("background image and video are mutually exclusive".into()); }
    let oneiron = background.is_none() && video.is_none();
    let video = video.map(VideoSource::start).transpose()?;
    let bounds: ComposerBounds = Rc::new(RefCell::new(None));
    let chat_frame = ChatFrameState::default();
    let attachment = Rc::new(RefCell::new(GlassButtonState::default()));
    let picker = Rc::new(RefCell::new(LocalFilePicker::default()));
    let sidebar_state = Rc::new(RefCell::new(SidebarShared::default()));
    let topbar_state = Rc::new(RefCell::new(TopbarShared::default()));
    let static_wallpaper = background.is_some();
    let ui_store = Store::open(ui_preferences);
    let (wallpaper_settings, wallpaper_error) = match ui_store.wallpaper() {
        Ok(settings) => (settings, None),
        Err(error) => (WallpaperSettings::default(), Some(format!("背景配置读取失败，原配置保留：{error}"))),
    };
    let graphics = Rc::new(RefCell::new(GraphicsState {
        status_animating: false, static_wallpaper, underlay: AcceptedUnderlay::default(), layout_inputs: LayoutInputs::default(),
        renderer: None, gpu_watch: None, gpu_paused: None, window: None, background, wallpaper_settings, oneiron, pending_wallpaper: None, svg: None, svg_task_running: false, video, pending_video: None, video_has_frame: false, video_frame_reports: 0, tick_pending: false, gpu_errors: None, gpu_device: None, gpu_identity_changed: false, registration_error: None, error_generation: 0, error: None, format: None,
        bounds: bounds.clone(), chat_frame: chat_frame.clone(), content_glass: Default::default(), divider_glass: Default::default(),
        dock_close_lights: Default::default(), project_glass: OverlayGlass::default(), media_glass: OverlayGlass::default(), history_bottom_glass: Default::default(), selected_session_glass: Default::default(), session_card_glass: Default::default(), session_menu_glass: Default::default(), composer_hidden: false, page_animating: false, attachment: attachment.clone(), picker: picker.clone(), sidebar: sidebar_state.clone(), sidebar_glass: Default::default(), topbar: topbar_state.clone(), logical_size: (1280, 800), scale: 1.0, active: true, paused: false,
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
        // Use the pre-close decision and one explicit quit after positive receipts.
        // GPUI clears windows before awaiting on_app_quit (200 ms; no quit veto there).
        cx.set_quit_mode(gpui::QuitMode::Explicit);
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
                window.set_window_title(match (oneiron, configured_workspace) {
                    (true, true) => "Oneiron — Pion · 工作区",
                    (true, false) => "Oneiron — Pion · 诊断预览",
                    (false, true) => "Pion — 工作区",
                    (false, false) => "Pion — 诊断预览",
                });
            }
            // WM keeps this surface alive while the shared close entry drains its owners.
            let request_close = Rc::new(move |cx: &mut App| shutdown::request(&close_state, &cx.to_async()));
            let wm_close = request_close.clone();
            window.on_window_should_close(cx, move |_, cx| { wm_close(cx); false });
            // Capture the original device even if underlay registration fails.
            if let Some((device, errors)) = gpui_linux::startup_toplevel(window).and_then(|t| t.shared_gpu()) {
                let mut state = window_state.borrow_mut();
                state.gpu_watch = Some(startup::watch_gpu(&errors, Rc::downgrade(&window_state), cx.to_async()));
                state.gpu_device = Some(device);
                state.gpu_errors = Some(errors);
            }
            let frame_app = cx.to_async();
            match HasWindowHandle::window_handle(window).map_err(|error| error.to_string()).and_then(|handle| {
                register_frame_underlay(handle.as_raw(), move |mut frame| {
                    let mut state = frame_state.borrow_mut();
                    let material = match state.draw(&mut frame) {
                        Ok(material) => material,
                        Err(error) => {
                            state.fail(error.clone());
                            drop(state);
                            shutdown::request(&frame_state, &frame_app);
                            anyhow::bail!(error);
                        }
                    };
                    let (width, height) = frame.size;
                    if material && !state.reported_frame {
                        if let Some(start) = startup_probe {
                            eprintln!("[pion-startup] stage=first_frame_submit elapsed_ms={:.3} size={}x{} present_feedback=none",
                                ms(start.elapsed()), width, height);
                        }
                        let owner = Rc::downgrade(&frame_state);
                        let app = frame_app.clone();
                        frame.after_present(move || startup::after_material_present(owner, app, (width, height)));
                    }
                    Ok(())
                }).map_err(|error| error.to_string())
            }) {
                Ok(guard) => {
                    let mut state = window_state.borrow_mut();
                    state.registration_error = Some(guard.error_state());
                    state.gpu_paused = Some(guard.startup_gpu_pause());
                    *app_registration.borrow_mut() = Some(guard);
                    if state.gpu_device.is_none() {
                        state.fail("original Wayland GPU unavailable; material startup stopped".into());
                        drop(state);
                        shutdown::request(&window_state, &cx.to_async());
                    }
                }
                Err(error) => {
                    window_state.borrow_mut().fail(error);
                    shutdown::request(&window_state, &cx.to_async());
                }
            }
            let content = cx.new(|cx| MainView::new(window, cx, bounds, attachment, picker, preferences.forced_colors, chat_frame));
            let settings = window_state.borrow().wallpaper_settings.clone();
            let preparation_error = if oneiron && !preferences.forced_colors {
                let (mut source, error) = match prepare_background(&settings, || cx.svg_renderer()) {
                    Ok(source) => (source, None),
                    Err(error) => (PreparedBackground::empty_svg(), Some(error)),
                };
                let mut state = window_state.borrow_mut();
                state.static_wallpaper = !settings.is_dawn_procedural();
                state.svg = source.take_playback().map(SvgFrames::new);
                state.pending_wallpaper = Some(source);
                error
            } else { None };
            content.update(cx, |view, cx| {
                view.set_wallpaper(&settings, window, cx);
                view.set_wallpaper_status(preparation_error.or_else(|| wallpaper_error.clone()), cx);
            });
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
            let selection = dock.clone();
            let chrome_close = request_close.clone();
            let topbar=cx.new(|cx| TopbarView::new(window,cx,topbar_state.clone(),preferences.forced_colors,dock.clone(),
                Box::new(move |tab,window,cx| {
                    selection.select(tab);
                    // A dock drop can commit directly in Topbar. Root may be
                    // leased during its own tab actions; read it after dispatch.
                    window.defer(cx, |window, cx| {
                        if let Some(root) = RootView::for_window(window, cx) {
                            root.update(cx, |root, cx| root.sync_chat_page(window, cx));
                        }
                    });
                }),
                Box::new(move |owner, window, cx| {
                    let request_close = chrome_close.clone();
                    window.defer(cx, move |window, cx| {
                        if RootView::topbar_window_control_allowed(&owner, window, cx) { request_close(cx); }
                    });
                })));
            topbar.update(cx, |view, cx| view.set_oneiron_navigation(Rc::new(|owner, nav, window, cx| {
                window.defer(cx, move |window, cx| {
                    if let Some(root) = RootView::for_window(window, cx) {
                        root.update(cx, |root, cx| root.navigate_topbar(&owner, nav, window, cx));
                    }
                });
            }), cx));
            if let Some(order) = window_state.borrow().ui_store.topbar_order() {
                topbar.update(cx, |view, cx| view.apply_order(order.keys(), window, cx));
            }
            let root_graphics = window_state.clone();
            let root = cx.new(|cx| {
                cx.subscribe_in(&content, window, |this: &mut RootView, owner, settings: &WallpaperSettings, window, cx| {
                    if owner != &this.content || !this.settings_open || !window.is_window_active()
                        || this.graphics.borrow().closing || this.graphics.borrow().panel.is_open()
                        || crate::sidebar::section_title(this.graphics.borrow().sidebar.borrow().section) != "外观" { return; }
                    let mut settings = settings.clone();
                    let reuse_dawn = {
                        let state = this.graphics.borrow();
                        // Applying an SVG leaves the last applied seed intact, even with a seed draft.
                        if !settings.is_dawn_procedural() { settings.dawn_seed = state.wallpaper_settings.dawn_seed; }
                        !state.preferences.forced_colors && state.oneiron && state.wallpaper_settings.is_dawn_procedural()
                            && settings.is_dawn_procedural()
                    };
                    let result = if reuse_dawn {
                        this.graphics.borrow_mut().apply_wallpaper(&settings, None)
                    } else {
                        prepare_background(&settings, || cx.svg_renderer()).and_then(|source| {
                            this.graphics.borrow_mut().apply_wallpaper(&settings, Some(source))
                        })
                    };
                    let status = Some(match result {
                        Ok(()) if this.graphics.borrow().preferences.forced_colors => "背景已保存，高对比模式下隐藏".to_owned(),
                        Ok(()) => "背景已应用".to_owned(),
                        Err(error) => error,
                    });
                    this.content.update(cx, |view, cx| view.set_wallpaper_status(status, cx));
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
                    cx.subscribe_in(&sidebar, window, |this: &mut RootView, sidebar, event: &crate::sidebar::organizer::SessionMenuIntent, window, cx| {
                        if *sidebar == this.sidebar { this.start_session_menu(event, window, cx); }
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
                        // Show the existing chat and status after an explicit Send;
                        // the backend still owns admission, the draft and any error.
                        if matches!(event, crate::composer_view::BackendComposerEvent::Send { .. }) {
                            this.oneiron_home = false;
                        }
                        cx.notify();
                        if close.is_some() {
                            let root_id = cx.entity_id();
                            let request_close = request_close.clone();
                            window.defer(cx, move |window, cx| {
                                if RootView::for_window(window, cx).is_some_and(|root| root.entity_id() == root_id) {
                                    request_close(cx);
                                }
                            });
                        }
                    }).detach();
                    cx.subscribe_in(&panel, window, |this: &mut RootView, _, event: &InteractionRequest, window, cx| {
                        let allowed = this.backend_input_allowed(window, cx);
                        if let Some(backend) = &mut this.backend { backend.interaction(event, allowed, cx); }
                    }).detach();
                    cx.subscribe_in(&panel, window, |this: &mut RootView, _, event: &WorkspaceRequest, window, cx| {
                        // The emitter has already admitted the fold and hidden the drawer.
                        // Its display token still goes through Workspace's ownership checks.
                        if matches!(event.action, WorkspaceAction::Model(_, ModelAction::Close)) {
                            if let Some(backend) = &mut this.backend {
                                backend.action(event, &this.content, window, cx);
                                cx.notify();
                            }
                            return;
                        }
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
                    let mut history_wake = backend.as_ref().and_then(backend_workspace::Workspace::attach_history_wake);
                    cx.spawn_in(window, async move |this, cx| {
                        let interval = Duration::from_millis(25);
                        let mut timer = cx.background_executor().timer(interval);
                        let mut early_budget = OWNER_PUMP_EARLY_BUDGET;
                        loop {
                            let timer_due = wait_for_owner_pump(Pin::new(&mut timer), &mut history_wake, &mut early_budget).await;
                            let keep = this.update_in(cx, |this: &mut RootView, window, cx| {
                                {
                                    let mut graphics = this.graphics.borrow_mut();
                                    if graphics.closing { return false; }
                                    if !graphics.reported_frame { return true; }
                                    if let Some(error) = graphics.observe_startup_error() { graphics.fail(error); }
                                    if graphics.error.is_some() {
                                        drop(graphics);
                                        shutdown::request(&this.graphics, &cx.to_async());
                                        return false;
                                    }
                                }
                                this.sync_project_picker(window, cx);
                                let visible = this.backend_visible(window, cx);
                                let owner_visible = this.backend_owner_visible(window, cx);
                                let (submitted, chat_requested) = {
                                    let graphics = this.graphics.borrow();
                                    let requested = graphics.sidebar.borrow().request_chat.is_some();
                                    (graphics.reported_frame && !graphics.closing, requested)
                                };
                                // Unadmitted sidebar clicks and F12 only pause input.
                                // The adopted page and backend selection own the picker lifetime.
                                let model_visible = visible && this.context_page.is_none();
                                let history_visible = model_visible && !chat_requested && !this.graphics.borrow().panel.is_open();
                                let media_visible = this.backend_media_visible(window, cx);
                                let clipboard_visible = this.clipboard_surface_visible(window, cx) && !this.workbench_child_open(cx);
                                let references_allowed = this.inline_references_allowed(window, cx);
                                let history_input_allowed = history_visible && references_allowed;
                                let catalog_input_allowed = visible && this.context_page.is_none() && this.selection_overlay_clear(window, cx);
                                // Capture the latest actual row click before an older ACK.
                                // Leave the shared intent untouched if render must first expose Chat,
                                // or when the click fails the current input/admission gates.
                                let queued_sidebar = catalog_input_allowed
                                    && this.backend.as_ref().is_some_and(|b| b.sidebar_open_needs_handoff())
                                    && chat_requested && !this.tab_input_blocked(window, cx, false);
                                let bottom_allowed = history_input_allowed && !this.workbench_child_open(cx);
                                let tool_images_visible = bottom_allowed && this.content.read(cx).queue_drawer_current(window, cx);
                                let auth_visible = this.auth_surface_visible(window, cx);
                                let menu_exposed = history_input_allowed && this.session_menu_exposed(window, cx)
                                    && (this.backend.as_ref().is_none_or(|backend| !backend.session_menu_pending())
                                        || !this.content.update(cx, |view, cx| view.navigation_blocked(window, cx, false)));
                                let Some(backend) = &mut this.backend else { return false; };
                                if !menu_exposed { backend.retire_session_menu(); }
                                let visibility_changed = backend.set_active(owner_visible, cx);
                                this.sync_workbench(window, cx);
                                let workbench_visible = (this.clone_drawer_allowed(window, cx)
                                    && this.backend.as_ref().is_some_and(|backend| backend.clone_drawer_current(cx)))
                                    || this.workbench_input_allowed(window, cx) || this.dock_git_allowed(window, cx);
                                let Some(backend) = &mut this.backend else { return false; };
                                let mut sidebar_admitted = false;
                                if queued_sidebar {
                                    let sidebar = this.graphics.borrow().sidebar.clone();
                                    let request = sidebar.borrow().request_chat.clone();
                                    if let Some(request) = request {
                                        sidebar_admitted = backend.defer_sidebar_session(request.catalog, request.route.as_deref(), false,
                                            catalog_input_allowed, &this.content, window, cx).unwrap_or(false);
                                        if sidebar_admitted {
                                            sidebar.borrow_mut().request_chat = None;
                                            this.oneiron_home = false;
                                            this.topbar.update(cx, |view, cx| view.select(TabId::Chat, window, cx));
                                        }
                                    }
                                }
                                let auth_changed = backend.set_auth_surface(auth_visible, cx);
                                backend.sync_workbench(workbench_visible, cx);
                                backend.retire_history_bottom(bottom_allowed, &this.content, cx);
                                let (keep, changed) = backend.poll(submitted, history_visible, model_visible, history_input_allowed, catalog_input_allowed, tool_images_visible, media_visible, references_allowed, clipboard_visible, &this.content, window, cx);
                                backend.sync_workbench(workbench_visible, cx);
                                let destination_committed = backend.take_workbench_destination_committed();
                                if destination_committed && this.context_page.is_some() {
                                    this.context_page = None;
                                    this.context_scope = None;
                                    this.sync_workbench(window, cx);
                                    cx.notify();
                                }
                                this.take_command_pane(history_input_allowed, window, cx);
                                let menu_exposed = menu_exposed && this.session_menu_exposed(window, cx);
                                this.finish_session_menu(menu_exposed, window, cx);
                                if changed || visibility_changed || auth_changed || sidebar_admitted {
                                    this.sync_chat_page(window, cx);
                                    cx.notify();
                                }
                                keep
                            });
                            if !matches!(keep, Ok(true)) { break; }
                            if timer_due { timer = cx.background_executor().timer(interval); }
                        }
                    }).detach();
                }
                RootView { terminal, content, sidebar, topbar, dock, graphics: root_graphics, panel_focus: cx.focus_handle(),
                    panel_search_focus: None, divider_focus: BTreeMap::new(), divider_grab: None, close_press: None, settings_open: false,
                    oneiron_home: starts_on_oneiron_home(oneiron, configured_workspace), oneiron_recents: Default::default(),
                    context_page: None, slash_auth_provider: None, context_scope: None,
                    history_bottom_hover: None, backend,
                    #[cfg(target_os = "linux")]
                    clipboard_read: None,
                    media_dialog, project_modal: None }
            });
            cx.new(|cx| gpui_base::Root::new(root, window, cx))
        });
        match result {
            Ok(window) => {
                state.borrow_mut().window = Some(window.into());
                if startup_probe.is_none() { cx.activate(true); }
            },
            Err(error) => {
                state.borrow_mut().fail(error.to_string());
                shutdown::request(&state, &cx.to_async());
            }
        }
    });
    drop(registration.borrow_mut().take());
    let state = graphics.borrow();
    if !state.finished { return Err("GPUI event loop ended outside the resource shutdown gate".into()); }
    state.error.clone().map_or(Ok(()), Err)
}
// Allow a wire receipt and a worker completion for each of two history chunks.
const OWNER_PUMP_EARLY_BUDGET: u8 = 4;

/// `true` means the original timer fired and should be rearmed after the pump.
/// Early turns keep that timer alive; the budget bounds work even on ready bursts.
async fn wait_for_owner_pump(mut timer: Pin<&mut impl Future<Output = ()>>,
    history_wake: &mut Option<HistoryWakeReceiver>, early_budget: &mut u8) -> bool {
    if let Some(wake) = history_wake.as_ref().filter(|_| *early_budget > 0) {
        let signal = {
            let mut recv = pin!(wake.recv());
            poll_fn(|cx| {
                if timer.as_mut().poll(cx).is_ready() { return Poll::Ready(None); }
                recv.as_mut().poll(cx).map(Some)
            }).await
        };
        match signal {
            Some(true) => { *early_budget -= 1; return false; }
            Some(false) => { *history_wake = None; timer.await; }
            None => {}
        }
    } else {
        timer.await;
    }
    // The upcoming normal pass also covers any hint already buffered.
    if let Some(wake) = history_wake { let _ = wake.try_recv(); }
    *early_budget = OWNER_PUMP_EARLY_BUDGET;
    true
}

#[cfg(test)]
#[path = "glass_window/model_focus_tests.rs"]
mod model_focus_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_wake_keeps_timer_priority_and_falls_back_on_budget_or_disconnect() {
        fn once(timer: impl Future<Output = ()>, wake: &mut Option<HistoryWakeReceiver>, budget: &mut u8) -> Poll<bool> {
            let timer = pin!(timer);
            let wait = wait_for_owner_pump(timer, wake, budget);
            pin!(wait).poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
        }
        let mut owner = pion_native_dev::read_only_owner::ReadOnlyOwner::new_interactive(1);
        let mut wake = Some(owner.attach_history_wake().unwrap());
        let worker = owner.history_wake_notifier().unwrap();
        let mut budget = OWNER_PUMP_EARLY_BUDGET;
        for remaining in (0..4).rev() {
            worker.notify();
            assert_eq!(once(std::future::pending(), &mut wake, &mut budget), Poll::Ready(false));
            assert_eq!(budget, remaining);
        }
        worker.notify();
        assert_eq!(once(std::future::pending(), &mut wake, &mut budget), Poll::Pending);
        assert_eq!(once(std::future::ready(()), &mut wake, &mut budget), Poll::Ready(true));
        assert_eq!(budget, OWNER_PUMP_EARLY_BUDGET);
        assert_eq!(once(std::future::pending(), &mut wake, &mut budget), Poll::Pending);
        worker.notify();
        assert_eq!(once(std::future::ready(()), &mut wake, &mut budget), Poll::Ready(true));
        assert_eq!(once(std::future::pending(), &mut wake, &mut budget), Poll::Pending);
        worker.notify();
        assert_eq!(once(std::future::pending(), &mut wake, &mut budget), Poll::Ready(false));
        drop(owner);
        worker.notify();
        assert_eq!(once(std::future::pending(), &mut wake, &mut budget), Poll::Pending);
        assert!(wake.is_none());
        assert_eq!(once(std::future::ready(()), &mut wake, &mut budget), Poll::Ready(true));
    }

    #[test]
    fn chat_binding_keeps_the_source_draft_until_the_backend_adopts_a_route() {
        use crate::draft_media::DraftMedia;
        use serde_json::json;

        const A: &str = "session:/fixture/a.jsonl\0a";
        const B: &str = "session:/fixture/b.jsonl\0b";
        const C: &str = "session:/fixture/c.jsonl\0c";
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            let mut entities = None;
            let win = cx.open_window(WindowOptions::default(), |window, cx| {
                let page = cx.new(|cx| {
                    let mut view = MainView::new(window, cx, Default::default(), Default::default(),
                        Picker::default(), false, Default::default());
                    view.enable_backend_composer(window, cx);
                    view
                });
                let rail = cx.new(|cx| {
                    let mut view = SidebarView::new(window, cx, Default::default(), false);
                    view.start_in_sessions();
                    view.set_backend_sessions("/fixture", [A, B, C].into_iter().map(|r| (r.into(), r.into())).collect());
                    view
                });
                entities = Some((page.clone(), rail));
                cx.new(|cx| gpui_base::Root::new(page, window, cx))
            }).unwrap();
            let (page, rail) = entities.unwrap();
            win.update(cx, |_, window, cx| {
                let dock = DockHandle::default();
                sync_chat_page(&page, &rail, &dock, Some(A), window, cx);
                let media = DraftMedia::parse(&json!([{"id":"attachment-0a0529ec-99dd-4049-a3ba-bba56991caa1",
                    "name":"image.png","mimeType":"image/png","width":1,"height":1,"byteLength":16}]), &json!([])).unwrap();
                let source = page.read(cx).backend_draft_entity(A, cx).unwrap();
                let original = page.update(cx, |view, cx| {
                    let empty = view.backend_draft_receipt(A, cx).unwrap();
                    view.restore_backend_draft(A, &empty, "原稿 📝", &media, window, cx).unwrap()
                });
                for highlight in [Some(B), None, Some(C)] {
                    rail.update(cx, |view, _| { view.select_backend_route(highlight); });
                    assert_eq!(rail.read(cx).active_session().as_deref(), highlight);
                    sync_chat_page(&page, &rail, &dock, Some(A), window, cx);
                    assert_eq!(page.read(cx).backend_draft_entity(A, cx), Some(source));
                    assert_eq!(page.read(cx).backend_draft_receipt(A, cx), Some(original.clone()));
                    assert!(page.read(cx).backend_draft_entity(B, cx).is_none());
                    assert!(page.read(cx).backend_draft_entity(C, cx).is_none());
                }
                sync_chat_page(&page, &rail, &dock, Some(C), window, cx);
                assert_ne!(page.read(cx).backend_draft_entity(C, cx).unwrap(), source);
                sync_chat_page(&page, &rail, &dock, Some(A), window, cx);
                assert_eq!(page.read(cx).backend_draft_entity(A, cx), Some(source));
                assert_eq!(page.read(cx).backend_draft_receipt(A, cx), Some(original));
                assert_eq!(page.read(cx).backend_media(A, cx), Some(media));
            }).unwrap();
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn oneiron_home_is_a_default_for_diagnostics_only() {
        assert!(starts_on_oneiron_home(true, false));
        assert!(!starts_on_oneiron_home(true, true));
        assert!(!starts_on_oneiron_home(false, true));
        assert!(!starts_on_oneiron_home(false, false));
    }

    #[test]
    fn hidden_terminal_checks_only_rendered_workspace_descendants() {
        struct FocusTree(FocusHandle, FocusHandle, FocusHandle);
        impl Render for FocusTree {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().track_focus(&self.0)
                    .child(div().track_focus(&self.1))
                    .child(div().key_context(dock_view::TERMINAL_PANE_KEYS).child(div().track_focus(&self.2)))
            }
        }
        gpui_platform::headless().run(|cx| {
            let win = cx.open_window(WindowOptions::default(), |window, cx| cx.new(|cx| {
                let tree = FocusTree(cx.focus_handle(), cx.focus_handle(), cx.focus_handle());
                window.focus(&tree.1, cx);
                assert!(!terminal_has_workspace_focus(&tree.0, window, cx));
                tree
            })).unwrap();
            win.update(cx, |tree, window, cx| {
                for (handle, expected) in [(&tree.0, false), (&tree.1, false), (&tree.2, true)] {
                    window.focus(handle, cx);
                    assert_eq!(terminal_has_workspace_focus(&tree.0, window, cx), expected);
                }
            }).unwrap();
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn workspace_tab_keys_outrank_root_and_preserve_textarea_in_the_real_keymap() {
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
            cx.bind_keys([
                gpui::KeyBinding::new("tab", gpui_base::input::IndentInline, None),
                gpui::KeyBinding::new("shift-tab", gpui_base::input::OutdentInline, None),
            ]);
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
            let terminal = ["Root", "PionGlassWorkspace PionGlassTabKeys", "PionTerminal"];
            let terminal_without_shell_focus = ["Root", WORKSPACE_KEYS, "PionTerminal"];
            assert_eq!(resolve("tab", &textarea)[0], baseline[0]);
            assert!(resolve("shift-tab", &textarea)[0].ends_with("OutdentInline"));
            for key in ["tab", "shift-tab"] {
                assert!(resolve(key, &scene).is_empty());
                assert!(resolve(key, &terminal).is_empty());
                assert!(resolve(key, &terminal_without_shell_focus).is_empty());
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
    fn native_text_outline_keeps_both_glyph_scopes_and_respects_forced_colors() {
        assert_eq!(native_text_outline(1.5, false, None, None), Some(TextOutline { radius: 1.5, title_glow: None, sender_glow: None }));
        let held = Some(HeldTitle { bounds: [20., 30., 68., 62.], strength: 0.7 });
        let sender = Some(SenderGlow { bounds: [700., 510., 780., 540.], strength: 0.4 });
        let outline = native_text_outline(1.5, false, held, sender).unwrap();
        let glow = outline.title_glow.unwrap();
        assert_eq!(glow.bounds, [30., 45., 102., 93.]);
        assert_eq!(glow.strength, 0.7);
        let blue = gpui::rgb(pion_raytrace_lab::ui_material::UI_BLUE_SRGB);
        assert_eq!(glow.color, [blue.r, blue.g, blue.b]);
        assert_eq!(outline.sender_glow, sender);
        assert_eq!(native_text_outline(1.5, true, held, sender), None);
    }
}
