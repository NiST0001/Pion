//! Standalone and shared-device owner for the deterministic glass renderer.
use std::sync::{Arc, Mutex};
use bytemuck::Zeroable;
use wgpu::util::DeviceExt;
use crate::{antialias::AntiAliasing, dot_matrix::{DotAnimation, DotMatrix}, gpu_types::{GpuPrimitive, GpuUniforms},
    scene::Scene,
    ui_material::{GpuUiLight, GpuUiMaterial, UiLightSpans}, ui_style::GpuUiStyle};

mod background;
mod layered;
mod layout;
mod resources;
mod settings;
mod transcript;
use resources::*;
use transcript::{ReplayCrops, ReplayFrost, TranscriptFrame, TranscriptPaint};
pub use layered::GlassFrame;
#[cfg(test)]
#[path = "composer_source_tests.rs"]
mod composer_source_tests;
#[path = "lens_preview.rs"]
mod lens;
#[path = "chat_glass.rs"]
mod chat_glass;
mod reflections;
pub use reflections::{PreparedReflections, ReflectionPreparation};

#[cfg(test)]
pub(crate) const LENS_UNIFORM_SIZE: usize = chat_glass::ChatGlass::UNIFORM_SIZE as usize;

#[cfg(test)]
pub(crate) fn material_shader_sources() -> (String, String) {
    (lens::source(), lens::resolve_source())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderOptions {
    pub render_scale: f32,
    /// Screen-space glass reflection recipe.
    pub glass_reflections: bool,
    /// Admit layout-owned UI emitters, including the attachment Cross.
    pub ui_lights: bool,
}
impl Default for RenderOptions {
    fn default() -> Self {
        Self { render_scale: 1.0, glass_reflections: true, ui_lights: true }
    }
}
impl RenderOptions {
    pub fn validate(&self) -> Result<(), String> {
        if !self.render_scale.is_finite() || self.render_scale <= 0.0 {
            return Err("expected positive finite render scale".into());
        }
        Ok(())
    }

}

struct Pipelines {
    lens: lens::LensPipelines,
    // Opposite reflection recipe at the same target format; no frame images.
    alternate_lens: Option<lens::LensPipelines>,
    frost: lens::FrostPipelines,
}
/// The primitive records read by screen glass, at their actual BVH-ordered indices.
#[derive(Clone, Copy)]
struct LensPrimitiveSlots([Option<(u32, GpuPrimitive)>; 4]);

impl LensPrimitiveSlots {
    fn from_primitives(primitives: &[GpuPrimitive]) -> Self {
        Self(Scene::first_ui_glass_indices(primitives)
            .map(|index| index.map(|i| (i as u32, primitives[i]))))
    }

    fn indices(&self) -> [u32; 4] {
        self.0.each_ref().map(|record| record.as_ref().map_or(u32::MAX, |&(index, _)| index))
    }

    fn changed_records<'a>(&'a self, accepted: Option<&'a Self>) -> impl Iterator<Item = (u32, &'a GpuPrimitive)> + 'a {
        self.0.iter().enumerate().filter_map(move |(slot, record)| {
            // Missing slots use the uniform sentinel; their old bytes are unreachable.
            let (index, primitive) = record.as_ref()?;
            // Compare the complete GPU record bitwise, including its material index.
            let unchanged = accepted.and_then(|old| old.0[slot].as_ref()).is_some_and(|(old_index, old_primitive)|
                old_index == index && bytemuck::bytes_of(old_primitive) == bytemuck::bytes_of(primitive));
            (!unchanged).then_some((*index, primitive))
        })
    }
}

struct SceneBuffers {
    primitives: wgpu::Buffer,
    materials: wgpu::Buffer,
    accepted_lens_slots: Option<LensPrimitiveSlots>,
}
struct FrameResources {
    lens_optics: wgpu::BindGroup,
    lens_resolve: wgpu::BindGroup,
    frost: lens::FrostFrame,
    background_view: wgpu::TextureView,
    // The native backdrop is accepted only after the normal frame validation and poll.
    background_valid: bool,
    // Accepted same-frame ink, including sidebar-only frames without an atlas.
    replay_active: bool,
    transcript: Option<TranscriptFrame>,
    layered: Option<layered::LayeredFrame>,
    hdr: wgpu::Texture,
    hdr_view: wgpu::TextureView,
    #[cfg(test)]
    reflected: wgpu::Texture,
    reflected_view: wgpu::TextureView,
    guide: wgpu::Texture,
    guide_view: wgpu::TextureView,
    size: (u32, u32),
    frost_valid: bool,
    lens_valid: bool,
}

// Owned as a unit: the shared forced-colors launch never constructs this graph.
#[doc(hidden)]
pub struct Optics {
    pipelines: Pipelines,
    uniform: wgpu::Buffer,
    lens_input_uniform: wgpu::Buffer,
    ui_style_buffer: wgpu::Buffer,
    ui_material_buffer: wgpu::Buffer,
    ui_lights_buffer: wgpu::Buffer,
    ui_lights_capacity: usize,
    buffers: SceneBuffers,
    frame: FrameResources,
}

/// Passive fault breadcrumbs for the ordinary material command buffers on the
/// original device. Excludes GPUI, present and forced colors.
#[derive(Clone, Copy, Debug, Default)]
pub struct MaterialProgress {
    pub submit_calls: u64,
    pub submit_returns: u64,
    pub last_observed_idle: Option<u64>,
}

impl MaterialProgress {
    fn observed_poll(&mut self, status: wgpu::PollStatus) {
        if status == wgpu::PollStatus::QueueEmpty { self.last_observed_idle = Some(self.submit_returns); }
    }
}

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    optics: Option<Optics>,
    sidebar_glass: Option<crate::glass_surface::GlassSurface>,
    topbar_glass: Option<crate::glass_surface::GlassSurface>,
    chat_glass: chat_glass::ChatGlass,
    chat_dirty: bool,
    accepted_chat_coating: [u32; 4],
    ui_material_snapshot: crate::ui_material::UiMaterialSnapshot,
    ui_material_input: crate::ui_material::UiMaterialSnapshot,
    ui_material_color: [f32;3],
    ui_lights_input: Vec<crate::ui_material::UiLight>,
    ui_light_gains: Option<settings::LightGains>,
    overrides: crate::appearance::UiOverrides,
    target_index: u32,
    ui_brightness: f32,
    light_exposure: f32,
    light_attenuation: f32,
    reflection_exposure: f32,
    reflection_attenuation: f32,
    chat_viewport_height: Option<f32>,
    ui_color: [f32;3],
    glass_brightness: f32,
    ui_lights: Vec<crate::ui_material::UiLight>,
    ui_lights_upload: Option<Vec<GpuUiLight>>,
    ui_light_attenuations: Vec<f32>,
    ui_light_spans: UiLightSpans,
    ui_dirty: bool,
    // Requests a resolve on the next normal frame without retiring HDR/R/guide.
    display_dirty: bool,

    scene: Scene,
    errors: Arc<Mutex<Option<String>>>,
    device_loss: Arc<std::sync::OnceLock<String>>,
    options: RenderOptions,
    startup_options: RenderOptions,
    glass: bool,

    exposure_ev: f32,
    reflection_strength: f32,
    glass_roughness: f32,
    background_blur: f32,
    blur_quality: u32,
    glass_dispersion: f32,
    // Presence of sparse v1 global fields, independent of their values.
    global_appearance_mask: u64,
    glass_edge_width: f32,
    glass_surface: Option<crate::glass_surface::GlassSurface>,
    composer_visible: bool,
    composer_clip: Option<[f32; 4]>,
    oneiron_ui: bool,
    glass_color: [f32; 3],
    glass_opacity: f32,
    sharpen: f32,
    geometry_dirty: bool,
    image_background: Option<crate::image_background::ImageBackground>,
    media_revision: Option<(u64, u64)>,
    dot_matrix: Option<DotMatrix>,
    materials_dirty: bool,
    scene_seconds: f64,
    source_seconds: f64,
    aa: AntiAliasing,
    was_moving: bool,
    accepted_render_sequence: u64,
    material_progress: MaterialProgress,
    last_accepted_optics_dispatch: Option<bool>,
    gpu_timings: Option<crate::gpu_timings::GpuTimings>,
    #[cfg(test)]
    last_optical_passes: [bool; 3],
    // Accepted uniform payload; chat candidates further restrict early return.
}
// Legacy renderer-internal optical probes inspect frame textures directly.
// This test-only access keeps those full-optics fixtures unchanged.
#[cfg(test)]
impl std::ops::Deref for Renderer {
    type Target = Optics;
    fn deref(&self) -> &Optics { self.optics.as_ref().expect("full optics fixture") }
}
#[cfg(test)]
impl std::ops::DerefMut for Renderer {
    fn deref_mut(&mut self) -> &mut Optics { self.optics.as_mut().expect("full optics fixture") }
}

impl Renderer {
    fn validate_adapter(adapter: &wgpu::Adapter) -> Result<(), String> {
        let info = adapter.get_info();
        if info.device_type == wgpu::DeviceType::Cpu { return Err("software Vulkan adapter unavailable for this GPU experiment".into()); }
        let usages = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING;
        for format in [wgpu::TextureFormat::Rgba32Float, wgpu::TextureFormat::Rgba16Float] {
            if !adapter.get_texture_format_features(format).allowed_usages.contains(usages) {
                return Err(format!("required sampled/storage format unavailable: {format:?}"));
            }
        }
        // Frost samples linearly; the native backdrop and HDR also support
        // attachment operations and the same-frame transcript rectangle copy.
        let rgba16 = adapter.get_texture_format_features(BACKGROUND_FORMAT);
        if !rgba16.flags.contains(wgpu::TextureFormatFeatureFlags::FILTERABLE)
            || !rgba16.allowed_usages.contains(wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::RENDER_ATTACHMENT) {
            return Err("filterable Rgba16Float frame attachment unavailable".into());
        }
        let limits = adapter.limits();
        if !adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::FRAGMENT_STORAGE) {
            return Err("read-only fragment storage buffers unavailable for lens resolve".into());
        }
        validate_lens_limits(&limits, "adapter")
    }
    pub async fn new_shared(adapter: &wgpu::Adapter, device: wgpu::Device, queue: wgpu::Queue, width: u32, height: u32, format: wgpu::TextureFormat, options: RenderOptions, diagnostics: bool) -> Result<Self, String> {
        Self::new_shared_with_loss(adapter, device, queue, (width, height), format,
            options, diagnostics, Default::default()).await
    }
    /// The context's existing device-lost callback remains the sole callback.
    pub async fn new_shared_with_loss(adapter: &wgpu::Adapter, device: wgpu::Device, queue: wgpu::Queue,
        (width, height): (u32, u32), format: wgpu::TextureFormat, options: RenderOptions,
        diagnostics: bool, loss: Arc<std::sync::OnceLock<String>>) -> Result<Self, String> {
        Self::initialize_shared(adapter, device, queue, (width, height), format, options, diagnostics, loss, false).await
    }
    /// A forced-colors target clears to black. GPUI draws the foreground;
    /// appearance edits and snapshots still use the real scene settings.
    pub async fn new_shared_forced_colors(adapter: &wgpu::Adapter, device: wgpu::Device, queue: wgpu::Queue,
        size: (u32, u32), format: wgpu::TextureFormat, options: RenderOptions,
        loss: Arc<std::sync::OnceLock<String>>) -> Result<Self, String> {
        Self::initialize_shared(adapter, device, queue, size, format, options, false, loss, true).await
    }
    async fn initialize_shared(adapter: &wgpu::Adapter, device: wgpu::Device, queue: wgpu::Queue,
        (width, height): (u32, u32), format: wgpu::TextureFormat, options: RenderOptions,
        diagnostics: bool, loss: Arc<std::sync::OnceLock<String>>, forced_colors_only: bool) -> Result<Self, String> {
        options.validate()?;
        // Keep the shared target on hardware. A forced-colors clear needs no optics formats or bindings.
        let info = adapter.get_info();
        if forced_colors_only {
            if info.device_type == wgpu::DeviceType::Cpu { return Err("software GPU adapter unavailable for this GPU experiment".into()); }
        } else {
            Self::validate_adapter(adapter)?;
        }
        if !adapter.get_texture_format_features(format).allowed_usages.contains(wgpu::TextureUsages::RENDER_ATTACHMENT) { return Err("target format unavailable for rendering".into()); }
        let config = wgpu::SurfaceConfiguration { usage: wgpu::TextureUsages::RENDER_ATTACHMENT, format, color_space: wgpu::SurfaceColorSpace::Auto, width, height, present_mode: wgpu::PresentMode::Fifo, desired_maximum_frame_latency: 2, alpha_mode: wgpu::CompositeAlphaMode::Auto, view_formats: vec![] };
        Self::initialize( device, queue, config, options, diagnostics, Arc::new(Mutex::new(None)), loss, info, forced_colors_only).await
    }
    async fn initialize(device: wgpu::Device, queue: wgpu::Queue, config: wgpu::SurfaceConfiguration, options: RenderOptions, diagnostics: bool, errors: Arc<Mutex<Option<String>>>, device_loss: Arc<std::sync::OnceLock<String>>, info: wgpu::AdapterInfo, forced_colors_only: bool) -> Result<Self, String> {
        if let Some(reason) = device_loss.get() { return Err(format!("GPU initialization: device lost ({reason})")); }
        let limits = device.limits();
        let optical_size = startup_optical_size((config.width, config.height), &options, &limits, forced_colors_only)?;
        let scene = Scene::reference(true);
        scene.validate()?;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let optics = optical_size.map(|size| Optics::new(&device, &scene, config.format, options, size));
        let gpu_timings = (diagnostics && optical_size.is_some() && device.features().contains(wgpu::Features::TIMESTAMP_QUERY))
            .then(|| crate::gpu_timings::GpuTimings::new(&device, &queue));
        if let Some(error) = scope.pop().await { return Err(format!("GPU initialization validation: {error}")); }
        let optics = optics.transpose()?;
        let mode = if forced_colors_only { "forced colors; optics uninitialized" }
            else { "screen-space SDF glass; bounded displacement and mip Frost" };
        eprintln!("[oneiron-raytrace] {:?} {:?}; {mode}", info.backend, info.device_type);
        let defaults = crate::panel::PanelValues::default();
        Ok(Self {
            device, queue, config, optics,
            sidebar_glass: None, topbar_glass: None, chat_glass: Default::default(), chat_dirty: false,
            accepted_chat_coating: [0; 4], ui_material_snapshot: Default::default(),
            ui_material_input: Default::default(), ui_material_color: [1.0;3], ui_lights_input: Vec::new(), ui_light_gains: None,
            overrides: Default::default(), target_index: 0, ui_brightness: defaults.ui_brightness,
            light_exposure: defaults.light_exposure, light_attenuation: defaults.light_attenuation,
            reflection_exposure: defaults.reflection_exposure, reflection_attenuation: defaults.reflection_attenuation,
            chat_viewport_height: None,
            ui_color: defaults.ui_color, glass_brightness: defaults.glass_brightness,
            ui_lights: Vec::new(), ui_lights_upload: None, ui_light_attenuations: Vec::new(),
            ui_light_spans: UiLightSpans::from_gpu(&[]),
            ui_dirty: false, display_dirty: false,
            scene, errors, device_loss, options, startup_options: options, glass: defaults.glass,
            exposure_ev: defaults.exposure, reflection_strength: defaults.reflection_strength,
            glass_roughness: defaults.reflection_roughness, background_blur: defaults.background_blur,
            blur_quality: defaults.blur_quality,
            glass_dispersion: defaults.glass_dispersion, global_appearance_mask: 0,
            glass_edge_width: defaults.glass_edge_width, glass_surface: None, composer_visible: true, composer_clip: None, oneiron_ui: false, glass_color: defaults.glass_color,
            glass_opacity: defaults.glass_opacity, sharpen: defaults.sharpen, geometry_dirty: false,
            image_background: None, media_revision: None, dot_matrix: None,
            materials_dirty: false,
            scene_seconds: 0.0, source_seconds: 0.0,
            aa: AntiAliasing::default(), was_moving: false,
            accepted_render_sequence: 0, material_progress: MaterialProgress::default(),
            last_accepted_optics_dispatch: None,
            gpu_timings,
            #[cfg(test)]
            last_optical_passes: [false; 3],
        })
    }
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        let Some(optics) = &self.optics else {
            validate_target_size(width, height, &self.device.limits())?;
            self.check_error()?;
            if (self.config.width, self.config.height) == (width, height) { return Ok(()); }
            self.config.width = width;
            self.config.height = height;
            self.chat_glass = Default::default();
            self.chat_viewport_height = None;
            self.chat_dirty = false;
            return Ok(());
        };
        let size = frame_size(width, height, &self.options, &self.device.limits())?;
        if (self.config.width, self.config.height) == (width, height) { return Ok(()); }
        self.check_error()?;
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let frame = FrameResources::new(&self.device, &optics.pipelines, &optics.uniform, &optics.lens_input_uniform, &optics.ui_material_buffer, &optics.ui_lights_buffer, &optics.ui_style_buffer, &optics.buffers, size, self.image_background.as_ref().map(|image|image.view()));
        let mut config = self.config.clone();
        config.width = width; config.height = height;
        let validation = pollster::block_on(scope.pop());
        if let Some(error) = validation { return Err(format!("resize validation: {error}")); }
        self.check_error()?;
        self.config = config;
        self.optics.as_mut().expect("optical resize").frame = frame;
        // The next host prepaint supplies the new logical viewport measurements.
        self.chat_glass = Default::default();
        self.chat_viewport_height = None;
        self.chat_dirty = false;
        Ok(())
    }
    /// Optional host-owned resolve cache is checked for representable byte size.
    pub fn admits_host_frame_image(&self, bytes: u64) -> bool {
        let Some(optics) = &self.optics else { return false; };
        let layered = if optics.frame.layered.is_some() { layered::image_bytes(optics.frame.size) } else { Some(0) };
        layered.and_then(|extra| extra.checked_add(bytes)).is_some()
    }
    pub fn needs_frame(&self, moving: bool) -> bool {
        let Some(Optics { frame, .. }) = &self.optics else { return false; };
        moving || self.was_moving
            || self.display_dirty || !frame.lens_valid || !frame.frost_valid
            || self.ui_dirty || self.geometry_dirty
            || self.ui_lights_upload.is_some() || self.ui_light_gains.is_none()
            || self.materials_dirty || (self.glass && self.chat_dirty)
            || self.chat_coating() != self.accepted_chat_coating
            || background_dirty(frame, self.image_background.is_some(), self.dot_matrix.as_ref(), self.scene_seconds)
    }
    /// Live switches with the startup render scale.
    pub fn render_options(&self) -> RenderOptions { self.options }

    /// Device identity is shared by cloned wgpu handles.
    pub fn uses_device(&self, device: &wgpu::Device) -> bool { self.device == *device }
    /// Snapshot only; never poll or wait on a failed device to construct a diagnostic.
    pub fn material_progress(&self) -> MaterialProgress { self.material_progress }
    /// Successful render_into work: true for optics + resolve, false for resolve alone.
    /// Forced colors has no optical receipt. On a render error the caller must discard it.
    pub fn last_accepted_optics_dispatch(&self) -> Option<bool> { self.last_accepted_optics_dispatch }

    /// The host owns the frame, target view and presentation.
    pub fn render_into(&mut self, moving: bool, forced_colors: bool, view: &wgpu::TextureView) -> Result<(), String> {
        self.glass_frame().render_into(moving, forced_colors, view)
    }
    fn render_target(&mut self, moving: bool, forced_colors: bool, view: &wgpu::TextureView,
        transcript: Option<TranscriptPaint<'_>>, plan: &layered::Plan) -> Result<(), String> {
        self.check_error()?;
        // Layout can insert glass with the global bevel; reapply per-object appearance
        // when its optical inputs are dirty. A settled display edit does not touch them.
        if let Some(optics) = &self.optics {
            if self.geometry_dirty || self.ui_dirty || !optics.frame.lens_valid {
                self.sync_appearances()?;
            } else {
                self.reapply_ui_lights()?;
            }
        } else if !forced_colors {
            return Err("forced-colors renderer requires a forced-colors target".into());
        }
        self.check_error()?;
        // A per-renderer ordinal for validated target renders, independent of diagnostics and media revisions.
        let render_sequence = self.accepted_render_sequence + 1;
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        if forced_colors {
            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("forced-colors") });
            {
                let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("forced-colors"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                    ..Default::default()
                });
            }
            if let Some(optics) = &mut self.optics {
                optics.frame.lens_valid = false;
                optics.frame.replay_active = false;
                optics.frame.transcript = None;
            }
            self.queue.submit(Some(encoder.finish()));
            if let Some(error) = pollster::block_on(scope.pop()) { return Err(format!("frame validation: {error}")); }
            self.poll_device(wgpu::PollType::Poll, "forced-colors frame poll")?;
            self.check_error()?;
            self.accepted_render_sequence = render_sequence;
            self.last_accepted_optics_dispatch = None;
            // Resume the optical pass; the untouched backdrop and pyramid can be reused.
            return Ok(());
        }
        let image_background = self.image_background.is_some();
        let dots_active = self.dot_matrix.is_some();
        let replay_active = transcript.is_some();
        let sidebar = transcript.as_ref().is_some_and(|(_, paint)| paint.sidebar.is_some());
        let (crops, foreground_id) = transcript.as_ref().map_or((ReplayCrops::default(), 0), |(crops, paint)| (*crops, paint.foreground_id));
        let transcript_frost = self.replay_frost(crops, foreground_id);
        let foreground_seat = foreground_id.checked_sub(3100)
            .and_then(|index| plan.foreground(index as usize));
        let layered_seats = plan.seats(self, sidebar);
        let layered_frame = !layered_seats.is_empty();
        if layered_frame {
            let size = self.optics.as_ref().expect("optical frame").frame.size;
            let popup = if crops.foreground[2] == 0 { Some(0) } else { Self::composited_source_temporary_bytes(crops.foreground) };
            let replay_bytes = crops.atlas().map_or(0, |a| a.drawer_capacity(size.1).bytes);
            let extra = layered::image_bytes(size).and_then(|b| b.checked_add(popup?)?.checked_add(replay_bytes)?.checked_add(transcript_frost.byte_size(size)?));
            if extra.is_none() {
                let _ = pollster::block_on(scope.pop());
                return Err("layered Screen image size overflow".into());
            }
        }
        let optics = self.optics.as_mut().expect("optical target passed mode check");
        let lens_slots = if let Some(accepted) = optics.buffers.accepted_lens_slots.filter(|_| !self.geometry_dirty) {
            accepted
        } else {
            // Derive after appearance sync: layout registration can reorder
            // even the slots that did not change geometry themselves.
            let slots = LensPrimitiveSlots::from_primitives(&self.scene.primitives);
            // Queued writes may land even when the frame fails. Until acceptance,
            // a retry must repopulate every referenced record, including on rollback.
            let accepted = optics.buffers.accepted_lens_slots.take();
            let stride = std::mem::size_of::<GpuPrimitive>() as u64;
            for (index, primitive) in slots.changed_records(accepted.as_ref()) {
                self.queue.write_buffer(&optics.buffers.primitives, u64::from(index) * stride, bytemuck::bytes_of(primitive));
            }
            slots
        };
        if self.materials_dirty {
            self.queue.write_buffer(&optics.buffers.materials, 0, bytemuck::cast_slice(&self.scene.materials));
        }
        if let Some(gpu) = &self.ui_lights_upload {
            // The uniform count bounds the live range, so the old tail need not be uploaded.
            if !gpu.is_empty() { self.queue.write_buffer(&optics.ui_lights_buffer, 0, bytemuck::cast_slice(gpu)); }
        }
        let background_dirty = background_dirty(&optics.frame, image_background, self.dot_matrix.as_ref(), self.scene_seconds);
        let frost_dirty = needs_frost_dispatch(background_dirty, optics.frame.frost_valid);
        let chat_upload = self.glass && self.chat_dirty;
        if chat_upload { self.chat_glass.upload(&self.queue, &optics.uniform); }
        // The GPUI paint span belongs only to this scene. Refresh it even when all
        // material knobs are static; its departure also restores wallpaper-only HDR.
        let source_changed = replay_active || optics.frame.replay_active;
        let optical_invalid = lens_inputs_invalid(optics.frame.lens_valid, source_changed, background_dirty || frost_dirty,
            // The nearest Base coating also contributes inside Screen transmission.
            // A display-only redraw would keep that optical term stale while static.
            self.ui_dirty || self.geometry_dirty || self.materials_dirty || chat_upload
                || self.chat_coating() != self.accepted_chat_coating);
        let optics = self.optics.as_ref().expect("optical target");
        // Like media, wallpapers use SDR resolve and the finite rear wall.
        // Procedural and contained SVG canvases already match the viewport here;
        // direct sight, Frost and reflection share that raster.
        self.write_uniforms(optics, image_background || dots_active, &lens_slots, crops, foreground_id, transcript_frost);
        // Intermediate post-tone coatings depend on exposure and local tint.
        let lens_dirty = optical_invalid || self.ui_lights_upload.is_some() || (layered_frame && self.display_dirty);
        let optics = self.optics.as_mut().expect("optical target");

        use crate::gpu_timings::Stage;
        let mut gpu_frame = self.gpu_timings.as_mut().and_then(|timings| timings.begin(crate::gpu_timings::FrameInfo {
            viewport: optics.frame.size, sequence: render_sequence, moving,
            recipe: u32::from(self.options.glass_reflections) * 2 + u32::from(self.options.ui_lights),
        }));
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("raytrace-frame") });
        if background_dirty {
            if let Some(dots) = &self.dot_matrix {
                dots.encode(&self.queue, &mut encoder, &optics.frame.background_view, optics.frame.size,
                    self.scene_seconds, gpu_frame.as_mut().map(|frame| frame.render_writes(Stage::DotBackground)));
            } else {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear empty backdrop"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &optics.frame.background_view, depth_slice: None, resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                    })], ..Default::default()
                });
            }
        }
        if frost_dirty {
            optics.frame.frost.encode(&mut encoder, &optics.pipelines.frost,
                gpu_frame.as_mut().map(|frame| frame.compute_writes(Stage::FrostPyramid)));
        }
        // Offline baseline uses the same aggregate graph interval as layered,
        // including replay paint/copy/Frost. Production timing stays unchanged.
        let old_timing_end = {
            #[cfg(test)]
            { if !layered_frame && lens_dirty && layered::single_approximation() {
                gpu_frame.as_mut().map(|f| f.begin_layered_span(&mut encoder))
            } else { None } }
            #[cfg(not(test))]
            { None::<u32> }
        };
        // The HDR output doubles as the native-coordinate GPUI paint attachment
        // *before* the single optical dispatch. Only admitted rectangles are copied.
        if !layered_frame {
            if optics.frame.layered.take().is_some() { optics.frame.transcript = None; }
            if transcript.is_some() { optics.clear_transcript_guide(&mut encoder); }
        }
        if layered_frame {
            if lens_dirty { if let Err(error) = optics.encode_layered(&self.device, &mut encoder, &layered_seats, foreground_seat, transcript, transcript_frost,
                self.image_background.as_ref().map(|image| image.view()), gpu_frame.as_mut()) {
                optics.frame.lens_valid = false;
                let validation = pollster::block_on(scope.pop());
                return Err(validation.map_or(error.clone(), |gpu| format!("{error}; GPU validation: {gpu}")));
            } }
        } else if let Some((crops, paint)) = transcript {
            if let Err(error) = optics.encode_transcript(&self.device, &mut encoder, crops, transcript_frost, paint,
                if old_timing_end.is_some() { None } else { gpu_frame.as_mut() }) {
                optics.frame.lens_valid = false;
                let validation = pollster::block_on(scope.pop());
                return Err(validation.map_or(error.clone(), |gpu| format!("{error}; GPU validation: {gpu}")));
            }
        } else {
            optics.frame.transcript = None;
        }
        // One full-raster optics dispatch on invalidation, zero on a cache hit.
        if lens_dirty && !layered_frame {
            let group = optics.frame.transcript.as_ref().map_or(&optics.frame.lens_optics, TranscriptFrame::optical_binding);
            compute(&mut encoder, &optics.pipelines.lens.compute, group, optics.frame.size,
                if old_timing_end.is_some() { None } else { gpu_frame.as_mut().map(|frame| frame.compute_writes(Stage::LensOptics)) });
        }
        if let (Some(frame),Some(end)) = (gpu_frame.as_ref(),old_timing_end) { frame.end_layered_span(&mut encoder,end); }
        // Every requested target needs a draw, including fresh host/swapchain targets
        // without dirty optical inputs. Resolve reads the retained HDR/R/guide and
        // derives the output footprint from fullscreen UVs on this attachment.
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("raytrace-resolve"),
                timestamp_writes: gpu_frame.as_mut().map(|frame| frame.render_writes(Stage::Resolve)),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                ..Default::default()
            });
            pass.set_pipeline(if layered_frame { &optics.pipelines.lens.layered_resolve } else { &optics.pipelines.lens.resolve });
            pass.set_bind_group(0, &optics.frame.lens_resolve, &[]);
            pass.draw(0..3, 0..1);
        }
        if let (Some(timings), Some(frame)) = (&self.gpu_timings, &gpu_frame) {
            timings.resolve(&mut encoder, frame);
        }
        let commands = encoder.finish();
        // From this point an error can leave any of the encoded textures changed.
        // Only acceptance below re-arms reuse; a retry overwrites the whole raster.
        optics.frame.lens_valid = false;
        if background_dirty || frost_dirty { optics.frame.frost_valid = false; }
        if background_dirty { optics.frame.background_valid = false; }
        self.material_progress.submit_calls += 1;
        self.queue.submit(Some(commands));
        self.material_progress.submit_returns = self.material_progress.submit_calls;
        // Retain submitted query/readback resources even if later validation fails.
        let gpu_submission = gpu_frame.and_then(|frame| self.gpu_timings.as_mut().map(|timings| timings.submitted(frame)));
        let validation = pollster::block_on(scope.pop());
        if let Some(error) = validation { return Err(format!("frame validation: {error}")); }
        self.check_error()?;
        let status = self.poll_device(wgpu::PollType::Poll, "material frame poll")?;
        self.check_error()?;
        self.material_progress.observed_poll(status);
        self.accepted_render_sequence = render_sequence;
        if let Some(submission) = gpu_submission { submission.accept(); }
        if let Some(timings) = &mut self.gpu_timings { timings.poll(); }
        // Publish only work accepted after validation and the existing device poll.
        let optics = self.optics.as_mut().expect("optical target");
        optics.buffers.accepted_lens_slots = Some(lens_slots);
        self.last_accepted_optics_dispatch = Some(lens_dirty);
        if background_dirty {
            if let Some(dots) = &mut self.dot_matrix { dots.accept(optics.frame.size, self.scene_seconds); }
            optics.frame.background_valid = true;
        }
        if frost_dirty { optics.frame.frost_valid = true; }
        optics.frame.lens_valid = true;
        optics.frame.replay_active = replay_active;
        #[cfg(test)]
        {
            self.last_optical_passes = [background_dirty, frost_dirty, lens_dirty];
        }
        self.display_dirty = false;
        self.ui_dirty = false;
        self.geometry_dirty = false;
        self.materials_dirty = false;
        self.ui_lights_upload = None;
        if chat_upload { self.chat_dirty = false; }
        self.accepted_chat_coating = self.chat_coating();
        self.was_moving = moving;
        if !moving { if let Some(timings) = &mut self.gpu_timings { timings.flush_idle(); } }
        Ok(())
    }

    fn chat_coating(&self) -> [u32; 4] {
        if !self.glass || self.chat_glass.count() == 0 { return [0; 4]; }
        let values = self.element_values(0);
        let [r, g, b] = values.glass_color.map(pion_ui::color::srgb_to_linear);
        [r, g, b, values.glass_opacity].map(f32::to_bits)
    }

    fn write_uniforms(&self, optics: &Optics, image_background: bool, slots: &LensPrimitiveSlots,
        crops: ReplayCrops, foreground_id: u32, transcript_frost: ReplayFrost) {

        let image_mode = u32::from(image_background);
        let hard_pixels = image_background && self.dot_matrix.as_ref().is_some_and(DotMatrix::is_procedural);
        let [index_composer, index_attachment, index_rail, index_bar] = slots.indices();
        let lens_input = [if self.composer_visible { index_composer } else { u32::MAX }, 0, 0, image_mode];
        let mut style = GpuUiStyle::new(index_rail, index_bar);
        style.set_light_spans(self.ui_light_spans);
        let color = self.ui_material_color.map(pion_ui::color::srgb_to_linear);
        style.emission_color = [color[0], color[1], color[2], self.ui_material_snapshot.emission.map_or(0.0, |e| e.viewport[1].recip())];
        let surfaces = [self.glass_surface, self.ui_material_snapshot.glass, self.sidebar_glass, self.topbar_glass];
        let reflections: [crate::panel::PanelValues; 4] = std::array::from_fn(|slot| self.element_values(3000 + slot as u64));
        let global_reflection = self.element_values(0);
        for (slot, appearance) in style.appearances.iter_mut().enumerate() {
            let v = self.element_values(3000 + slot as u64);
            let color = v.glass_color.map(pion_ui::color::srgb_to_linear);
            *appearance = crate::ui_style::GpuUiAppearance {
                coating: [color[0], color[1], color[2], v.glass_opacity],
                optical: [v.reflection_strength, v.reflection_roughness,
                    32.0*v.background_blur*v.background_blur*self.options.render_scale, u32::from(v.glass) as f32],
                // One logical pixel on this receiver. Changing the attachment or
                // lamp set must never change another glass's reflection filter.
                extra: [v.glass_brightness, surfaces[slot].map_or(self.options.render_scale, |s|
                    optics.frame.size.1 as f32 / s.viewport_height.max(1.0)),
                    if slot == 0 && self.oneiron_ui { 1.0 } else { 0.0 }, crate::ui_style::dispersion_ior_delta(v.glass_dispersion)],
            };
        }
        self.queue.write_buffer(&optics.ui_style_buffer, 0, bytemuck::bytes_of(&style));
        let mut ui = GpuUiMaterial::from_snapshot(self.ui_material_snapshot, index_attachment);
        ui.indices[3] = self.ui_lights.len() as u32;
        self.queue.write_buffer(&optics.ui_material_buffer, 0, bytemuck::bytes_of(&ui));
        let aa = self.aa.uniform();
        let chat_count = if self.glass { self.chat_glass.count() } else { 0 };
        let mut chat_optical = [0; 4];
        let mut chat_extra = [0; 4];
        if chat_count != 0 {
            let values = self.element_values(0);
            chat_optical = [values.reflection_strength, values.reflection_roughness,
                32.0*values.background_blur*values.background_blur*self.options.render_scale, values.glass_edge_width].map(f32::to_bits);
            chat_extra[0] = values.glass_brightness.to_bits();
            chat_extra[1] = self.chat_glass.foreground_start();
        }
        let uniforms = GpuUniforms {
            // The final four scene materials are the original F12 glass slots.
            // They retain the shared IOR layout; authored overrides live in the
            // style uniforms and chat always reads the global values.
            viewport: [optics.frame.size.0, optics.frame.size.1, chat_count,
                if chat_count != 0 { (self.scene.materials.len() - 4) as u32 } else { 0 }],
            look: [self.exposure_ev.exp2(), self.element_values(3001).light_attenuation,
                global_reflection.reflection_exposure, global_reflection.reflection_attenuation],
            background: reflections.map(|v| v.reflection_exposure),
            // Bits 0/1/2: manual sRGB, display-referred SDR, native hard pixel art.
            counts: [self.scene.primitives.len() as u32, 0, 0,
                u32::from(!self.config.format.is_srgb()) | (image_mode << 1) | (u32::from(hard_pixels) << 2)],
            reserved0: [self.chat_coating(), chat_optical],
            quality: [reflections[3].reflection_attenuation,
                self.chat_viewport_height.unwrap_or(optics.frame.size.1 as f32 / self.options.render_scale), self.sharpen, aa[0]],
            reserved1: chat_extra,
            reserved2: [self.blur_quality as f32, reflections[0].reflection_attenuation,
                reflections[1].reflection_attenuation, reflections[2].reflection_attenuation],
            post: [0.0, aa[1], aa[2], aa[3]],
            glass_optics: [crate::ui_style::dispersion_ior_delta(self.glass_dispersion), foreground_id as f32,
                if foreground_id != 0 { self.foreground_transcript_sigma() } else { 0.0 }, transcript_frost as u32 as f32],
            ..GpuUniforms::zeroed()
        };
        let clip = self.composer_clip.zip(self.glass_surface).map_or([-1.0e20, -1.0e20, 1.0e20, 1.0e20], |([l,t,r,b], s)| {
            let x = |v| 0.8 + (v - s.viewport_width) / s.viewport_height;
            let y = |v| 0.5 - v / s.viewport_height;
            [x(l), y(b), x(r), y(t)]
        });
        let source = [lens_input, crops.lower, crops.topbar, crops.foreground, clip.map(f32::to_bits)];
        self.queue.write_buffer(&optics.lens_input_uniform, 0, bytemuck::bytes_of(&source));
        self.queue.write_buffer(&optics.uniform, 0, bytemuck::bytes_of(&uniforms));
    }
    /// Ok means this device's submitted work completed; a retained GPU error is
    /// reported separately. Err means completion is unknown and the owner must
    /// retain this device, surface and native handles.
    pub fn finish(&self) -> Result<Option<String>, String> {
        self.poll_device(wgpu::PollType::wait_indefinitely(), "renderer finish")?;
        let error = self.check_error().err();
        if let Some(reason) = self.device_loss.get() {
            return Err(format!("renderer finish: GPU completion unknown: device lost ({reason})"));
        }
        Ok(error)
    }
    fn poll_device(&self, request: wgpu::PollType, stage: &str) -> Result<wgpu::PollStatus, String> {
        device_poll::poll_with_loss(&self.device_loss, || self.device.poll(request))
            .map_err(|error| format!("{stage}: GPU completion unknown: {error}"))
    }
    fn check_error(&self) -> Result<(), String> {
        check_device_error(&self.errors, &self.device_loss)
    }
}

fn check_device_error(errors: &Mutex<Option<String>>, device_loss: &std::sync::OnceLock<String>) -> Result<(), String> {
    if let Some(reason) = device_loss.get() { return Err(format!("GPU completion unknown: device lost ({reason})")); }
    let error = errors.lock().map_err(|_| "GPU error state poisoned")?;
    match &*error { Some(error) => Err(error.clone()), None => Ok(()) }
}
#[path = "../../gpui-wgpu/src/device_poll.rs"]
mod device_poll;

fn background_dirty(frame: &FrameResources, media: bool, dots: Option<&DotMatrix>, seconds: f64) -> bool {
    !media && (!frame.background_valid || dots.is_some_and(|dots| dots.dirty(frame.size, seconds)))
}

fn needs_frost_dispatch(background_dirty: bool, frost_valid: bool) -> bool {
    background_dirty || !frost_valid
}

fn lens_inputs_invalid(lens_valid: bool, source_changed: bool, backdrop_changed: bool, scene_optics_dirty: bool) -> bool {
    !lens_valid || source_changed || backdrop_changed || scene_optics_dirty
}

fn record_error(errors: &Mutex<Option<String>>, message: String) {
    if let Ok(mut error) = errors.lock() { if error.is_none() { *error = Some(message.chars().take(1024).collect()); } }
}

#[cfg(test)]
mod tests;
