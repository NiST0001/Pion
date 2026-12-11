//! Standalone and shared-device owner for the deterministic glass renderer.
use std::{collections::HashSet, sync::{Arc, Mutex}};
use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;
use crate::{antialias::AntiAliasing, dot_matrix::{DotAnimation, DotMatrix}, gpu_types::{GpuPrimitive, GpuUniforms},
    interaction::{Interaction, world_from_uv}, scene::{Scene, SceneParameters},
    ui_material::{GpuUiLight, GpuUiMaterial, UiLightSpans}, ui_style::GpuUiStyle};

#[path = "renderer_settings.rs"]
mod settings;
#[path = "renderer_transcript.rs"]
mod transcript;
#[path = "renderer_layered.rs"]
mod layered;
use transcript::{ReplayCrops, ReplayFrost, TranscriptFrame, TranscriptPaint};
#[cfg(test)]
#[path = "composer_source_tests.rs"]
mod composer_source_tests;
#[path = "lens_preview.rs"]
mod lens;
#[path = "chat_glass.rs"]
mod chat_glass;
#[path = "renderer_reflections.rs"]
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
    background_texture: wgpu::Texture,
    background_view: wgpu::TextureView,
    // The native backdrop is accepted only after the normal frame validation and poll.
    background_valid: bool,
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
/// original device. Excludes GPUI, overlay, present, capture waits and forced colors.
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
    surface: Option<wgpu::Surface<'static>>,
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
    panel_gpu: Option<crate::panel_gpu::PanelGpu>,
    image_background: Option<crate::image_background::ImageBackground>,
    media_revision: Option<(u64, u64)>,
    dot_matrix: Option<DotMatrix>,
    materials_dirty: bool,
    interaction: Interaction,
    scene_seconds: f64,
    submitted_scene_seconds: f64,
    source_seconds: f64,
    aa: AntiAliasing,
    scene_dirty: bool,
    was_moving: bool,
    capture_supported: bool,
    capture_pending: Option<crate::capture::CaptureOptions>,
    capture_buffer: Option<wgpu::Buffer>,
    capture_unknown: Option<String>,
    capture_requested: bool,
    accepted_render_sequence: u64,
    material_progress: MaterialProgress,
    last_accepted_optics_dispatch: Option<bool>,
    cpu_timings: Option<crate::cpu_timings::CpuTimings>,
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
    pub async fn new(instance: wgpu::Instance, surface: wgpu::Surface<'static>, width: u32, height: u32, options: RenderOptions) -> Result<Self, String> {
        Self::new_with_diagnostics(instance, surface, width, height, options, false).await
    }
    pub(crate) async fn new_with_diagnostics(instance: wgpu::Instance, surface: wgpu::Surface<'static>, width: u32, height: u32, options: RenderOptions, diagnostics: bool) -> Result<Self, String> {
        options.validate()?;
        let adapter = instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
            ..Default::default()
        }).await.map_err(|e| format!("Vulkan adapter: {e}"))?;
        let info = adapter.get_info();
        Self::validate_adapter(&adapter)?;
        let limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        let features = crate::gpu_timings::GpuTimings::required_features(adapter.features(), diagnostics);
        if diagnostics && !features.contains(wgpu::Features::TIMESTAMP_QUERY) { eprintln!("[pion-raytrace] GPU timestamps unavailable; CPU diagnostics remain enabled"); }
        let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor { label: Some("pion-raytrace-only"), required_features: features, required_limits: limits, ..Default::default() }).await.map_err(|e| format!("GPU device: {e}"))?;
        let errors = Arc::new(Mutex::new(None));
        let report = errors.clone();
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| record_error(&report, format!("GPU error: {error}"))));
        let device_loss = Arc::new(std::sync::OnceLock::new());
        let loss = device_loss.clone();
        device.set_device_lost_callback(move |reason, message| {
            if reason != wgpu::DeviceLostReason::Destroyed {
                let _ = loss.set(format!("{reason:?}: {message}"));
            }
        });
        let caps = surface.get_capabilities(&adapter);
        let format = [wgpu::TextureFormat::Bgra8UnormSrgb, wgpu::TextureFormat::Rgba8UnormSrgb, wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Rgba8Unorm].into_iter().find(|format| caps.formats.contains(format)).ok_or("surface has no supported SDR 8-bit color format")?;
        if !caps.present_modes.contains(&wgpu::PresentMode::Fifo) { return Err("FIFO presentation unavailable".into()); }
        let mut config = surface.get_default_config(&adapter, width.max(1), height.max(1)).ok_or("surface configuration unavailable")?;
        config.format = format;
        config.present_mode = wgpu::PresentMode::Fifo;
        config.desired_maximum_frame_latency = 2;
        config.alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) { wgpu::CompositeAlphaMode::Opaque } else { *caps.alpha_modes.first().ok_or("surface alpha mode unavailable")? };
        let capture_supported = caps.usages.contains(wgpu::TextureUsages::COPY_SRC);
        Self::initialize(Some(surface), device, queue, config, options, diagnostics, errors, device_loss, capture_supported, info, false).await
    }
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
    /// Lifetime opt-in for a shared target. Draws the existing black underlay and
    /// PanelGpu overlay, while F12 edits and snapshots still use the real scene
    /// and appearance settings. Ordinary optics require a new renderer.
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
        Self::initialize(None, device, queue, config, options, diagnostics, Arc::new(Mutex::new(None)), loss, false, info, forced_colors_only).await
    }
    async fn initialize(surface: Option<wgpu::Surface<'static>>, device: wgpu::Device, queue: wgpu::Queue, config: wgpu::SurfaceConfiguration, options: RenderOptions, diagnostics: bool, errors: Arc<Mutex<Option<String>>>, device_loss: Arc<std::sync::OnceLock<String>>, capture_supported: bool, info: wgpu::AdapterInfo, forced_colors_only: bool) -> Result<Self, String> {
        if let Some(reason) = device_loss.get() { return Err(format!("GPU initialization: device lost ({reason})")); }
        let limits = device.limits();
        let optical_size = startup_optical_size((config.width, config.height), &options, &limits, forced_colors_only)?;
        let scene = Scene::reference(true);
        scene.validate()?;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        if let Some(surface) = &surface { surface.configure(&device, &config); }
        let optics = optical_size.map(|size| Optics::new(&device, &scene, config.format, options, size));
        let gpu_timings = (diagnostics && optical_size.is_some() && device.features().contains(wgpu::Features::TIMESTAMP_QUERY))
            .then(|| crate::gpu_timings::GpuTimings::new(&device, &queue));
        if let Some(error) = scope.pop().await { return Err(format!("GPU initialization validation: {error}")); }
        let optics = optics.transpose()?;
        let mode = if forced_colors_only { "forced colors; optics uninitialized" }
            else { "screen-space SDF glass; bounded displacement and mip Frost" };
        eprintln!("[pion-raytrace] {:?} {:?}; {mode}", info.backend, info.device_type);
        let defaults = crate::panel::PanelValues::default();
        Ok(Self {
            surface, device, queue, config, optics,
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
            panel_gpu: None, image_background: None, media_revision: None, dot_matrix: None,
            materials_dirty: false, interaction: Interaction::default(),
            scene_seconds: 0.0, submitted_scene_seconds: 0.0, source_seconds: 0.0,
            aa: AntiAliasing::default(), scene_dirty: false, was_moving: false,
            capture_supported, capture_pending: None, capture_buffer: None, capture_unknown: None,
            capture_requested: false, accepted_render_sequence: 0, material_progress: MaterialProgress::default(),
            last_accepted_optics_dispatch: None,
            cpu_timings: diagnostics.then(crate::cpu_timings::CpuTimings::default), gpu_timings,
            #[cfg(test)]
            last_optical_passes: [false; 3],
        })
    }
    pub(crate) fn request_capture(&mut self, options: crate::capture::CaptureOptions) -> Result<(), String> {
        if self.surface.is_none() { return Err("capture unavailable for shared targets".into()); }
        if self.capture_requested { return Err("capture already requested".into()); }
        if !self.capture_supported { return Err("surface COPY_SRC unavailable".into()); }
        if let Some((w, h)) = options.expected_size { crate::capture::layout(w, h)?; }
        options.validate_path()?;
        self.check_error()?;
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        self.config.usage |= wgpu::TextureUsages::COPY_SRC;
        self.surface.as_ref().expect("standalone surface").configure(&self.device, &self.config);
        if let Some(error) = pollster::block_on(scope.pop()) { return Err(format!("capture surface configuration: {error}")); }
        self.capture_requested = true;
        self.capture_pending = Some(options);
        Ok(())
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
        if self.device_loss.get().is_none() {
            if let Some(surface) = &self.surface { surface.configure(&self.device, &config); }
        }
        let validation = pollster::block_on(scope.pop());
        if let Some(error) = validation { return Err(format!("resize validation: {error}")); }
        self.check_error()?;
        self.end_drag(false);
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
        moving || self.was_moving || self.capture_pending.as_ref().is_some_and(|request|
            request.expected_size.is_none_or(|size| size == (self.config.width, self.config.height)))
            || self.display_dirty || !frame.lens_valid || !frame.frost_valid
            || self.ui_dirty || self.geometry_dirty
            || self.ui_lights_upload.is_some() || self.ui_light_gains.is_none()
            || self.scene_dirty || self.materials_dirty || (self.glass && self.chat_dirty)
            || self.chat_coating() != self.accepted_chat_coating
            || background_dirty(frame, self.image_background.is_some(), self.dot_matrix.as_ref(), self.scene_seconds)
    }
    /// Live switches with the startup render scale.
    pub fn render_options(&self) -> RenderOptions { self.options }

    fn global_panel_values(&self, paused: bool) -> crate::panel::PanelValues {
        crate::panel::PanelValues { ramps: crate::ramps::RampSet { scene: self.scene.ramps }, paused, glass: self.glass,
            ui_lights: self.options.ui_lights, glass_reflections: self.options.glass_reflections,
            glass_edge_width: self.glass_edge_width, glass_color: self.glass_color,
            glass_opacity: self.glass_opacity, sharpen: self.sharpen, reflection_strength: self.reflection_strength,
            reflection_roughness: self.glass_roughness, background_blur: self.background_blur, glass_dispersion: self.glass_dispersion,
            blur_quality: self.blur_quality,
            exposure: self.exposure_ev,
            light_exposure: self.light_exposure, light_attenuation: self.light_attenuation,
            reflection_exposure: self.reflection_exposure, reflection_attenuation: self.reflection_attenuation,
            ui_brightness: self.ui_brightness, ui_color:self.ui_color, glass_brightness: self.glass_brightness, target_index: 0, override_mask: self.global_appearance_mask,
            curve_brightness: self.scene.parameters.curve_brightness, curve_width: self.scene.parameters.curve_width,
            curve_saturation: self.scene.parameters.curve_saturation, particle_brightness: self.scene.parameters.particle_brightness,
            particle_size: self.scene.parameters.particle_size, particle_saturation: self.scene.parameters.particle_saturation,
            motion_speed: self.scene.parameters.motion_speed, anti_alias: self.aa.enabled,
            aa_strength: self.aa.strength, aa_threshold: self.aa.threshold, aa_radius: self.aa.radius }
    }
    pub fn apply_panel_edit(&mut self, edit: crate::panel::PanelEdit) -> Result<(), String> {
        use crate::panel::Control;
        if self.apply_instance_edit(edit)? { return Ok(()); }
        let mut options = self.options;
        if settings::apply_render_switch(&mut options, edit)? {
            self.set_live_options(options)?;
            self.global_appearance_mask |= edit.control.bit();
            return Ok(());
        }
        if let Some(target) = edit.control.ramp_target() {
            let ramp=edit.ramp.filter(pion_ui::ScalarRamp::validate).ok_or("invalid Ramp payload")?;
            let mut ramps=self.scene.ramps;
            // Legacy scene values survive as data; they have no optical consumer.
            if ramps.set(target,ramp) { self.scene.set_ramps(ramps); }
            return self.check_error();
        }
        if edit.ramp.is_some() { return Err("Ramp payload requires its typed target".into()); }
        let value = edit.value;
        if !value.is_finite() { return Err("panel value must be finite".into()); }
        let boolean = || match value { 0.0 => Ok(false), 1.0 => Ok(true), _ => Err("panel boolean must be 0 or 1".to_string()) };
        match edit.control {
            Control::Target | Control::UiBrightness | Control::UiRed | Control::UiGreen | Control::UiBlue
            | Control::GlassBrightness | Control::LightExposure | Control::LightAttenuation
            | Control::ReflectionExposure | Control::ReflectionAttenuation => unreachable!("appearance edit dispatched above"),
            Control::CurveBrightnessRamp | Control::CurveWidthRamp | Control::CurveSaturationRamp | Control::ParticleBrightnessRamp | Control::ParticleSizeRamp | Control::ParticleSaturationRamp => return Err("Ramp payload requires its typed target".into()),
            Control::Paused => {
                boolean()?;
                self.ui_dirty = true;
                self.sync_appearances()
            }
            Control::CurveBrightness | Control::CurveWidth | Control::CurveSaturation | Control::ParticleBrightness | Control::ParticleSize | Control::ParticleSaturation | Control::MotionSpeed => {
                let mut parameters = self.scene.parameters;
                match edit.control {
                    Control::CurveBrightness => parameters.curve_brightness = value,
                    Control::CurveWidth => parameters.curve_width = value,
                    Control::CurveSaturation => parameters.curve_saturation = value,
                    Control::ParticleBrightness => parameters.particle_brightness = value,
                    Control::ParticleSize => parameters.particle_size = value,
                    Control::ParticleSaturation => parameters.particle_saturation = value,
                    Control::MotionSpeed => parameters.motion_speed = value,
                    _ => unreachable!(),
                }
                self.scene.set_parameters(parameters);
                return self.check_error();
            }
            Control::AntiAlias => {
                self.display_dirty |= self.aa.set_enabled(boolean()?);
                return self.check_error();
            }
            Control::AaStrength => {
                self.display_dirty |= self.aa.set_strength(value.clamp(0.0, 1.0));
                return self.check_error();
            }
            Control::AaThreshold => {
                self.display_dirty |= self.aa.set_threshold(value.clamp(0.01, 0.25));
                return self.check_error();
            }
            Control::AaRadius => {
                self.display_dirty |= self.aa.set_radius(value.clamp(0.5, 2.0));
                return self.check_error();
            }
            Control::Sharpen | Control::Exposure => {
                let (setting, value) = if edit.control == Control::Sharpen {
                    (&mut self.sharpen, value.clamp(0.0, 10.0))
                } else {
                    (&mut self.exposure_ev, value.clamp(-6.0, 6.0))
                };
                self.display_dirty |= *setting != value;
                *setting = value;
                return self.check_error();
            }
            Control::Glass | Control::EdgeWidth | Control::GlassRed | Control::GlassGreen | Control::GlassBlue
            | Control::Opacity | Control::ReflectionStrength | Control::ReflectionRoughness | Control::BackgroundBlur
            | Control::GlassDispersion =>
                unreachable!("appearance edit dispatched above"),
            Control::Defaults => {
                self.set_live_options(self.startup_options)?;
                self.reset_global_appearance()
            }
            Control::UiLights | Control::GlassReflections | Control::BlurQuality => unreachable!("global controls dispatched above"),
        }
    }
    fn reset_global_appearance(&mut self) -> Result<(), String> {
        let defaults = crate::panel::PanelValues::default();
        self.set_global_appearance(&defaults);
        self.ui_light_gains = None;
        self.sharpen = defaults.sharpen;
        self.exposure_ev = defaults.exposure;
        self.aa = AntiAliasing::default();
        self.scene.set_ramps(Default::default());
        self.scene.set_parameters(SceneParameters::default());
        self.ui_dirty = true;
        self.sync_appearances()
    }

    fn set_live_options(&mut self, next: RenderOptions) -> Result<(), String> {
        self.check_error()?;
        next.validate()?;
        let current = self.options;
        let reflection_changed = current.glass_reflections != next.glass_reflections;
        let lighting_changed = reflection_changed || current.ui_lights != next.ui_lights;
        if !lighting_changed { return Ok(()); }

        let spans = if !next.ui_lights {
            UiLightSpans::from_gpu(&[])
        } else if let Some(gpu) = &self.ui_lights_upload {
            UiLightSpans::from_gpu(&gpu[..self.ui_lights.len()])
        } else {
            let gpu = self.ui_lights.iter().map(|light| light.gpu()).collect::<Result<Vec<_>, _>>()?;
            UiLightSpans::from_gpu(&gpu)
        };
        if let Some(optics) = &self.optics {
            let oom = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
            let internal = self.device.push_error_scope(wgpu::ErrorFilter::Internal);
            let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
            let new_lens = (reflection_changed && optics.pipelines.alternate_lens.is_none()).then(||
                optics.pipelines.lens.with_reflection_mode(&self.device, next));
            let lens = new_lens.as_ref().unwrap_or_else(|| if reflection_changed {
                optics.pipelines.alternate_lens.as_ref().expect("opposite lens recipe")
            } else { &optics.pipelines.lens });
            let frame = &optics.frame;
            let media = self.image_background.as_ref().map(|image| image.view());
            let optical = frame.optical_group(&self.device, lens, &optics.uniform, &optics.lens_input_uniform,
                &optics.ui_material_buffer, &optics.ui_lights_buffer, &optics.ui_style_buffer, &optics.buffers, media);
            let resolve = frame.resolve_group(&self.device, lens, &optics.uniform, &optics.lens_input_uniform,
                &optics.buffers, &optics.ui_material_buffer, &optics.ui_lights_buffer, &optics.ui_style_buffer);
            let validation = pollster::block_on(scope.pop());
            let internal = pollster::block_on(internal.pop());
            let oom = pollster::block_on(oom.pop());
            self.check_error()?;
            // A failed creation can also cause validation errors in dependent bindings.
            let error = oom.or(internal).map(|error| format!("F12 optics creation: {error}"))
                .or_else(|| validation.map(|error| format!("F12 optics validation: {error}")));
            if let Some(error) = error {
                // Restore callers may report bad preferences nonfatally. GPU
                // creation faults still belong to the original renderer owner.
                record_error(&self.errors, error.clone());
                return Err(error);
            }
            let optics = self.optics.as_mut().expect("active optics");
            let frame = &mut optics.frame;
            if reflection_changed {
                let alternate = optics.pipelines.alternate_lens.take().or(new_lens).expect("validated opposite lens recipe");
                optics.pipelines.alternate_lens = Some(std::mem::replace(&mut optics.pipelines.lens, alternate));
            }
            (frame.lens_optics, frame.lens_resolve) = (optical, resolve);
            if let Some(source) = &mut frame.transcript {
                source.invalidate_optics();
            }
            // The backdrop Frost seed/reduce inputs and bindings are unchanged.
            frame.lens_valid = false;
        }
        if !next.ui_lights {
            // Keep attachment geometry, but retire both emitter snapshots
            // and their upload. Enabling waits for a fresh layout snapshot.
            self.ui_material_input.emission = None;
            self.ui_material_snapshot.emission = None;
            self.ui_lights_input.clear();
            self.ui_lights.clear();
            self.ui_light_attenuations.clear();
            self.ui_lights_upload = Some(Vec::new());
        }
        self.ui_light_spans = spans;
        self.options.ui_lights = next.ui_lights;
        self.options.glass_reflections = next.glass_reflections;
        self.display_dirty = true; // Also retires the host's resolved underlay via needs_frame.
        Ok(())
    }
    pub fn set_scene_time(&mut self, seconds: f64) {
        if !seconds.is_finite() || seconds < self.source_seconds { return; }
        if !self.motion_running() {
            // Track elapsed host time without scheduling an empty backdrop.
            self.source_seconds = seconds;
            return;
        }
        let next = phase_step(self.scene_seconds, seconds-self.source_seconds, self.scene.parameters.motion_speed);
        self.source_seconds = seconds;
        if !self.is_dragging() { self.scene_seconds = next; }
    }
    pub fn begin_drag(&mut self, uv: [f32; 2], grab_radius: f32) -> bool {
        let Some(Optics { frame, .. }) = &self.optics else { return false; };
        let aspect = frame.size.0 as f32/frame.size.1 as f32;
        let ready = if self.image_background.is_some() {
            frame.frost_valid
        } else { frame.background_valid };
        let began = ready && world_from_uv(uv, aspect)
            .is_some_and(|point| {let enabled=self.enabled_glasses();self.interaction.begin_filtered(&self.scene,point,grab_radius,enabled)});
        if began {
            // Freeze the pose used by picking: pending active time belongs to
            // an unsubmitted frame. Carry its bias through release/resume.
            self.scene_seconds = self.submitted_scene_seconds;
            self.scene_dirty = true;
        }
        began
    }
    pub fn drag_to(&mut self, uv: [f32; 2]) -> bool {
        let Some(Optics { frame, .. }) = &self.optics else { return false; };
        let aspect = frame.size.0 as f32/frame.size.1 as f32;
        let changed = world_from_uv(uv, aspect).is_some_and(|point| self.interaction.move_to(point));
        self.scene_dirty |= changed;
        changed
    }
    pub fn end_drag(&mut self, commit: bool) -> bool {
        let ended = self.interaction.finish(commit);
        self.scene_dirty |= ended;
        ended
    }
    pub fn is_dragging(&self) -> bool { self.interaction.is_dragging() }
    pub fn motion_running(&self) -> bool {
        self.optics.is_some() && self.scene.parameters.motion_speed > 0.0
            && self.dot_matrix.as_ref().is_some_and(DotMatrix::is_dawn_procedural)
    }
    /// Install a top-down, straight-alpha sRGB SVG raster at device-supported dimensions.
    /// Contains the full composition on the existing finite Z=0 backdrop.
    pub fn set_svg_dot_background(&mut self, width: u32, height: u32, rgba: &[u8],
        _animation: DotAnimation) -> Result<(), String> {
        self.install_dot_background(|device, queue| DotMatrix::new_svg(device, queue, width, height, rgba))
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
        eprintln!("[pion-raytrace] media source={source} frame={sequence} {width}x{height}; {mode}");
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
    /// Apply layout-owned glass and emission without invalidating the backdrop.
    fn set_ui_materials_inner(&mut self, snapshot: crate::ui_material::UiMaterialSnapshot) -> Result<(), String> {
        self.check_error()?;
        snapshot.validate()?;
        if snapshot == self.ui_material_snapshot { return Ok(()); }
        let previous = self.ui_material_snapshot;
        let edge = self.element_values(3001).glass_edge_width;
        if self.scene.set_ui_glass(snapshot.glass, edge)? {
            if let Err(error) = self.scene.validate() {
                if let Err(rollback) = self.scene.set_ui_glass(previous.glass, edge) {
                    record_error(&self.errors, format!("UI material rollback: {rollback}"));
                }
                // Rollback may reorder primitives even when the stable IDs are unchanged.
                self.geometry_dirty = true;
                return Err(error);
            }
            self.geometry_dirty = true;
        }
        self.ui_material_snapshot = snapshot;
        self.ui_dirty = true;
        Ok(())
    }

    /// Update the two independent layout panels; publish IDs only after scene validation.
    pub fn set_glass_panels(&mut self, sidebar: Option<crate::glass_surface::GlassSurface>, topbar: Option<crate::glass_surface::GlassSurface>) -> Result<bool, String> {
        self.check_error()?;
        for surface in [sidebar, topbar].into_iter().flatten() { surface.world_geometry().map_err(str::to_owned)?; }
        if self.sidebar_glass == sidebar && self.topbar_glass == topbar { return Ok(false); }
        let sidebar_edge = self.element_values(3002).glass_edge_width;
        let topbar_edge = self.element_values(3003).glass_edge_width;
        let result = (|| {
            let mut changed = self.scene.set_sidebar_glass(sidebar, sidebar_edge)?;
            changed |= self.scene.set_topbar_glass(topbar, topbar_edge)?;
            self.scene.validate()?;
            Ok(changed)
        })();
        let changed = match result { Ok(changed) => changed, Err(error) => {
            for result in [self.scene.set_sidebar_glass(self.sidebar_glass, sidebar_edge),
                self.scene.set_topbar_glass(self.topbar_glass, topbar_edge)] {
                if let Err(rollback) = result { record_error(&self.errors, format!("panel rollback: {rollback}")); }
            }
            self.geometry_dirty = true;
            return Err(error);
        }};
        let heights = |surfaces: [Option<crate::glass_surface::GlassSurface>; 2]| surfaces.map(|s| s.map(|s| s.viewport_height));
        let scale_changed = heights([sidebar, topbar]) != heights([self.sidebar_glass, self.topbar_glass]);
        self.sidebar_glass = sidebar;
        self.topbar_glass = topbar;
        self.geometry_dirty |= changed;
        self.ui_dirty |= scale_changed;
        Ok(changed || scale_changed)
    }

    /// Replaces the frame's transient measured glass list (at most 256).
    /// Chat bubbles and workspace dividers share this optical descriptor budget.
    /// Later entries own overlaps. An empty list retires all these surfaces.
    /// Invalid snapshots leave the previous request unchanged.
    pub fn set_chat_glass(&mut self, surfaces: &[crate::glass_surface::ChatGlassSurface]) -> Result<bool, String> {
        self.set_layout_glass(surfaces, None)
    }

    /// Replaces the transient list with ordinary surfaces and, optionally, one
    /// separately mounted circular sidebar lens. The lens shares the 256-entry
    /// budget, occupies the final live slot, and may layer over structural glass.
    /// Submit `None` to retire it. Invalid snapshots leave the old list in place.
    pub fn set_layout_glass(&mut self, surfaces: &[crate::glass_surface::ChatGlassSurface],
        sidebar_lens: Option<crate::glass_surface::ChatGlassSurface>) -> Result<bool, String> {
        Ok(self.replace_chat_glass(chat_glass::ChatGlass::new(surfaces, sidebar_lens)?,
            surfaces.first().or(sidebar_lens.as_ref()).map(|s| s.surface.viewport_height)))
    }

    /// Replaces measured glass with ordinary patches and finite foreground slabs.
    /// Foreground tuples carry world-space front Z; they share the original
    /// 256-descriptor budget, clip, material and resolve path. Empty lists retire all.
    /// Invalid depth or geometry leaves the previous snapshot intact.
    pub fn set_depth_layout_glass(&mut self, surfaces: &[crate::glass_surface::ChatGlassSurface],
        foreground: &[(crate::glass_surface::ChatGlassSurface, f32)]) -> Result<bool, String> {
        Ok(self.replace_chat_glass(chat_glass::ChatGlass::with_depth(surfaces, foreground, None)?,
            surfaces.first().or_else(|| foreground.first().map(|s| &s.0)).map(|s| s.surface.viewport_height)))
    }

    /// Replaces the bounded transient snapshot with octagonal session cards,
    /// ordinary measured surfaces and explicit-depth foreground glass.
    /// Cards paint first and derive the chamfer from the measured size. Submit
    /// menus and controls that overlap the composer as foreground. Later entries
    /// within each group paint above earlier ones; all share the 256-entry budget.
    /// Empty input retires the list; errors preserve it.
    pub fn set_oneiron_layout_glass(&mut self, surfaces: &[crate::glass_surface::ChatGlassSurface],
        foreground: &[(crate::glass_surface::ChatGlassSurface, f32)],
        session_cards: &[crate::glass_surface::ChatGlassSurface]) -> Result<bool, String> {
        self.set_oneiron_layout_glass_scoped(surfaces, foreground, session_cards, &[])
    }

    /// Like `set_oneiron_layout_glass`, with transcript-owned raised glass.
    /// Its finite slabs paint between ordinary glass and normal foreground,
    /// and are masked only by the actual live Composer silhouette.
    pub fn set_oneiron_layout_glass_scoped(&mut self, surfaces: &[crate::glass_surface::ChatGlassSurface],
        foreground: &[(crate::glass_surface::ChatGlassSurface, f32)],
        session_cards: &[crate::glass_surface::ChatGlassSurface],
        transcript: &[(crate::glass_surface::ChatGlassSurface, f32)]) -> Result<bool, String> {
        Ok(self.replace_chat_glass(chat_glass::ChatGlass::with_scopes(
            surfaces, foreground, session_cards, transcript, None)?,
            surfaces.first().or(session_cards.first()).or_else(|| foreground.first().map(|s| &s.0))
                .or_else(|| transcript.first().map(|s| &s.0)).map(|s| s.surface.viewport_height)))
    }

    /// Root's in-flow Raised entries carry `true`; deferred/overlay entries
    /// carry `false`. The transcript list also retains its original Composer cut.
    pub fn set_oneiron_layout_glass_body_scoped(&mut self, surfaces: &[crate::glass_surface::ChatGlassSurface],
        foreground: &[(crate::glass_surface::ChatGlassSurface, f32, bool)],
        session_cards: &[crate::glass_surface::ChatGlassSurface],
        transcript: &[(crate::glass_surface::ChatGlassSurface, f32, bool)]) -> Result<bool, String> {
        Ok(self.replace_chat_glass(chat_glass::ChatGlass::with_body_scopes(surfaces, foreground, session_cards, transcript)?,
            surfaces.first().or(session_cards.first()).or_else(|| foreground.first().map(|s| &s.0))
                .or_else(|| transcript.first().map(|s| &s.0)).map(|s| s.surface.viewport_height)))
    }

    fn replace_chat_glass(&mut self, chat: chat_glass::ChatGlass, viewport_height: Option<f32>) -> bool {
        if self.chat_glass == chat && self.chat_viewport_height == viewport_height { return false; }
        self.chat_glass = chat;
        self.chat_viewport_height = viewport_height;
        self.chat_dirty = true;
        true
    }

    fn set_ui_lights_inner(&mut self, lights: &[crate::ui_material::UiLight], attenuations: &[f32]) -> Result<bool, String> {
        self.check_error()?;
        if settings::light_snapshot_matches(lights, attenuations, &self.ui_lights, &self.ui_light_attenuations) { return Ok(false); }
        let stride = std::mem::size_of::<GpuUiLight>() as u64;
        let limits = self.device.limits();
        let max = (u64::from(limits.max_storage_buffer_binding_size).min(limits.max_buffer_size) / stride)
            .min(u64::from(u32::MAX));
        let blocks = crate::ui_material::light_storage_blocks(lights.len())
            .ok_or("UI light storage size overflow")?;
        if blocks as u64 > max { return Err("UI lights exceed device limits".into()); }
        let mut ids = HashSet::with_capacity(lights.len());
        let mut gpu: Vec<_> = lights.iter().map(|light| {
            if !ids.insert(light.id) { return Err("duplicate UI light id".into()); }
            light.gpu()
        }).collect::<Result<_, String>>()?;
        let spans = UiLightSpans::from_gpu(&gpu);
        crate::ui_material::append_light_attenuations(&mut gpu, attenuations);
        if let Some(optics) = &self.optics && gpu.len() > optics.ui_lights_capacity {
            let capacity = gpu.len().checked_next_power_of_two().filter(|&n| n as u64 <= max).unwrap_or(gpu.len());
            let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("ui-lights"),
                size: capacity as u64 * stride, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
            let lens = optics.optical_group(&self.device, &buffer, self.image_background.as_ref().map(|image| image.view()));
            let resolve = optics.frame.resolve_group(&self.device, &optics.pipelines.lens, &optics.uniform,
                &optics.lens_input_uniform, &optics.buffers, &optics.ui_material_buffer, &buffer, &optics.ui_style_buffer);
            if let Some(error) = pollster::block_on(scope.pop()) { return Err(format!("UI lights validation: {error}")); }
            self.check_error()?;
            // Publish both bindings with the buffer only after the whole replacement validates.
            let optics = self.optics.as_mut().expect("optical light buffer");
            optics.ui_lights_buffer = buffer;
            optics.ui_lights_capacity = capacity;
            (optics.frame.lens_optics, optics.frame.lens_resolve) = (lens, resolve);
        }
        self.ui_lights.clear();
        self.ui_lights.extend_from_slice(lights);
        self.ui_light_attenuations.clear();
        self.ui_light_attenuations.extend_from_slice(attenuations);
        // Schedule resolve (and reflected optics, if enabled) without reapplying scene appearance.
        self.ui_light_spans = spans;
        self.ui_lights_upload = Some(gpu);
        Ok(true)
    }

    /// Layout presence only. Keep the standalone primitive and the user's
    /// sparse appearance intact while the GPUI composer has no visible slot.
    /// Visible logical-pixel clip, independent of the full authored contour.
    pub fn set_composer_clip(&mut self, clip: Option<[f32; 4]>) -> Result<bool, String> {
        if clip.is_some_and(|r| !r.into_iter().all(f32::is_finite) || r[0] > r[2] || r[1] > r[3]) {
            return Err("invalid Composer clip".into());
        }
        if self.composer_clip == clip { return Ok(false); }
        self.composer_clip = clip;
        self.ui_dirty = true;
        Ok(true)
    }

    pub fn set_composer_visible(&mut self, visible: bool) {
        if self.composer_visible != visible {
            self.ui_dirty = true;
            self.composer_visible = visible;
        }
    }

    /// Apply the transient Oneiron composer preset and chamfer.
    pub fn set_oneiron_ui(&mut self, enabled: bool) -> Result<(), String> {
        if self.oneiron_ui == enabled { return Ok(()); }
        self.oneiron_ui = enabled;
        self.scene.set_composer_chamfered(enabled);
        self.ui_dirty = true;
        self.display_dirty = true;
        self.sync_appearances()
    }

    pub fn set_glass_surface(&mut self, surface: crate::glass_surface::GlassSurface) -> Result<(), String> {
        surface.world_geometry().map_err(str::to_string)?;
        if self.glass_surface == Some(surface) { return Ok(()); }
        self.geometry_dirty |= self.scene.set_glass_surface(surface, self.element_values(3000).glass_edge_width)?;
        self.ui_dirty |= self.glass_surface.map(|s| s.viewport_height) != Some(surface.viewport_height);
        self.glass_surface = Some(surface);
        Ok(())
    }
    pub fn toggle_glass(&mut self) -> Result<(), String> {
        self.end_drag(false);
        self.glass = !self.glass;
        self.sync_appearances()?;
        self.ui_dirty = true;
        Ok(())
    }
    pub fn status(&self) -> String {
        let selected = self.interaction.selected().map(|id| self.scene.object_label(id)).unwrap_or_else(|| "none".into());
        let Some(optics) = &self.optics else {
            return format!("强制色彩 | {}×{}", self.config.width, self.config.height);
        };
        format!("确定性玻璃 | {}×{} ({:.2}×) · EV {:+.2} | {}: {selected}", optics.frame.size.0,
            optics.frame.size.1, self.options.render_scale, self.exposure_ev,
            if self.is_dragging() { "drag" } else { "selected" })
    }
    pub fn render(&mut self, moving: bool, panel: &crate::panel::PanelDraw, scale: f32, forced_colors: bool) -> Result<(), String> {
        let timing = (self.cpu_timings.is_some() && !forced_colors).then(crate::cpu_timings::FrameTiming::start);
        self.check_error()?;
        let surface = self.surface.as_ref().ok_or("standalone render requires a surface")?;
        // Acquisition has submitted no new work. An explicitly stale/lost
        // swapchain can be reconfigured once without replaying a submission.
        let mut attempt = 0;
        let target = loop {
            match surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(frame) | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => break frame,
                status if may_reconfigure(&status, attempt) => {
                    self.check_error()?;
                    eprintln!("[pion-raytrace] stale surface; reconfigure once before new submission");
                    surface.configure(&self.device, &self.config);
                    attempt += 1;
                }
                status => return Err(format!("surface acquisition stopped: {status:?}")),
            }
        };
        let texture = target.texture.clone();
        let view = texture.create_view(&Default::default());
        let queue = self.queue.clone();
        self.render_target(moving, panel, scale, forced_colors, &texture, &view, Some(Box::new(move || queue.present(target))), timing, None)
    }
    /// Device identity is shared by cloned wgpu handles.
    pub fn uses_device(&self, device: &wgpu::Device) -> bool { self.device == *device }
    /// Draw the panel over a caller-owned, already rendered target.
    pub fn render_overlay(&mut self, view: &wgpu::TextureView, panel: &crate::panel::PanelDraw, scale: f32) -> Result<(), String> {
        if panel.commands.is_empty() { return Ok(()); }
        self.check_error()?;
        if self.config.width == 0 || self.config.height == 0 || !scale.is_finite() || scale <= 0.0 {
            return Err("panel invalid size or scale".into());
        }
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let gpu = self.panel_gpu.get_or_insert_with(|| crate::panel_gpu::PanelGpu::new(&self.device, self.config.format));
        let prepared = gpu.prepare(&self.device, &self.queue, panel, (self.config.width, self.config.height), scale);
        if prepared.is_ok() {
            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("panel-overlay") });
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("panel-overlay"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
                    ..Default::default()
                });
                gpu.paint(&mut pass);
            }
            self.queue.submit(Some(encoder.finish()));
        }
        let validation = pollster::block_on(scope.pop());
        self.poll_device(wgpu::PollType::Poll, "panel overlay poll")?;
        if let Some(error) = validation { return Err(format!("panel validation: {error}")); }
        self.check_error()?;
        prepared
    }
    /// Snapshot only; never poll or wait on a failed device to construct a diagnostic.
    pub fn material_progress(&self) -> MaterialProgress { self.material_progress }
    /// Successful render_into work: true for optics + resolve, false for resolve alone.
    /// Forced colors has no optical receipt. On a render error the caller must discard it.
    pub fn last_accepted_optics_dispatch(&self) -> Option<bool> { self.last_accepted_optics_dispatch }

    /// Acquisition and presentation belong to the caller; CPU present statistics are omitted.
    pub fn render_into(&mut self, moving: bool, panel: &crate::panel::PanelDraw, scale: f32, forced_colors: bool, target: &wgpu::Texture, view: &wgpu::TextureView) -> Result<(), String> {
        self.render_target(moving, panel, scale, forced_colors, target, view, None, None, None)
    }
    fn render_target(&mut self, moving: bool, panel: &crate::panel::PanelDraw, scale: f32, forced_colors: bool, target: &wgpu::Texture, view: &wgpu::TextureView, mut present: Option<Box<dyn FnOnce()>>, mut timing: Option<crate::cpu_timings::FrameTiming>, transcript: Option<TranscriptPaint<'_>>) -> Result<(), String> {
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
        if let Some(timing) = &mut timing { timing.mark(0); }
        self.check_error()?;
        if forced_colors && self.capture_pending.is_some() { return Err("capture disabled in forced colors".into()); }
        // A per-renderer ordinal for validated target renders, independent of diagnostics and media revisions.
        let render_sequence = self.accepted_render_sequence + 1;
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        if !panel.commands.is_empty() {
            let gpu = self.panel_gpu.get_or_insert_with(|| crate::panel_gpu::PanelGpu::new(&self.device, self.config.format));
            if let Err(error) = gpu.prepare(&self.device, &self.queue, panel, (self.config.width, self.config.height), scale) {
                let validation = pollster::block_on(scope.pop());
                return Err(validation.map_or(error.clone(), |gpu| format!("{error}; GPU validation: {gpu}")));
            }
        }
        if forced_colors {
            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("panel-forced-colors") });
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("panel-forced-colors"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                    ..Default::default()
                });
                if !panel.commands.is_empty() { if let Some(gpu) = &self.panel_gpu { gpu.paint(&mut pass); } }
            }
            if let Some(optics) = &mut self.optics {
                optics.frame.lens_valid = false;
                optics.frame.transcript = None;
            }
            self.queue.submit(Some(encoder.finish()));
            if let Some(present) = present.take() { present(); }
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
        // Only admitted local replay reaches here. Bind the native raster and
        // exact crop atlas before the single lens dispatch.
        let (crops, foreground_id) = transcript.as_ref().map_or((ReplayCrops::default(), 0), |(crops, paint)| (*crops, paint.foreground_id));
        let transcript_frost = self.replay_frost(crops, foreground_id);
        let foreground_seat = foreground_id.checked_sub(3100)
            .and_then(|index| self.chat_glass.optical_layers().get(index as usize).copied())
            .map(|(rank, depth, _)| (rank, depth));
        let layered_seats = self.layered_seats();
        let layered_frame = !layered_seats.is_empty();
        if layered_frame {
            let size = self.optics.as_ref().expect("optical frame").frame.size;
            let popup = if crops.foreground[2] == 0 { Some(0) } else { Self::composited_source_temporary_bytes(crops.foreground) };
            let replay_bytes = crops.atlas().map_or(Some(0), |a| Some(a.bytes));
            let extra = layered::image_bytes(size).and_then(|b| b.checked_add(popup?)?.checked_add(replay_bytes?)?.checked_add(transcript_frost.byte_size(size)?));
            if extra.is_none() {
                let _ = pollster::block_on(scope.pop());
                return Err("layered Screen image size overflow".into());
            }
        }
        if self.scene_dirty || self.geometry_dirty {
            self.geometry_dirty |= self.scene.set_pose(self.scene_seconds, self.interaction.offsets());
        }
        let optics = self.optics.as_mut().expect("optical target passed mode check");
        let lens_slots = if let Some(accepted) = optics.buffers.accepted_lens_slots.filter(|_| !self.geometry_dirty) {
            accepted
        } else {
            // Derive after appearance sync and pose: layout registration can reorder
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
        let source_changed = transcript.is_some() || optics.frame.transcript.is_some();
        let optical_invalid = lens_inputs_invalid(optics.frame.lens_valid, source_changed, background_dirty || frost_dirty,
            // The nearest Base coating also contributes inside Screen transmission.
            // A display-only redraw would keep that optical term stale while static.
            self.ui_dirty || self.geometry_dirty || self.materials_dirty || chat_upload
                || self.chat_coating() != self.accepted_chat_coating);
        let optics = self.optics.as_ref().expect("optical target");
        // Like media, wallpapers use SDR resolve and the finite rear wall.
        // Dawn and contained SVG canvases already match the viewport here;
        // direct sight, Frost and reflection share that raster.
        self.write_uniforms(optics, image_background || dots_active, &lens_slots, crops, foreground_id, transcript_frost);
        // Intermediate post-tone coatings depend on exposure and local tint.
        let lens_dirty = optical_invalid || self.ui_lights_upload.is_some() || (layered_frame && self.display_dirty);
        let optics = self.optics.as_mut().expect("optical target");

        if let Some(timing) = &mut timing { timing.mark(1); }
        use crate::gpu_timings::Stage;
        let capture_pending = self.capture_pending.is_some();
        let mut gpu_frame = if !capture_pending {
            self.gpu_timings.as_mut().and_then(|timings| timings.begin(crate::gpu_timings::FrameInfo {
                viewport: optics.frame.size, sequence: render_sequence, moving,
                recipe: u32::from(self.options.glass_reflections) * 2 + u32::from(self.options.ui_lights),
            }))
        } else { None };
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
            if !panel.commands.is_empty() { if let Some(gpu) = &self.panel_gpu { gpu.paint(&mut pass); } }
        }
        let capture_now = !moving && self.capture_pending.as_ref().is_some_and(|request|
            request.expected_size.is_none_or(|size| size == (self.config.width, self.config.height)));
        if capture_now {
            let (row, size) = match crate::capture::layout(self.config.width, self.config.height) {
                Ok(layout) => layout,
                Err(error) => { let _ = pollster::block_on(scope.pop()); return Err(error); }
            };
            if size > self.device.limits().max_buffer_size {
                let _ = pollster::block_on(scope.pop());
                return Err("capture exceeds GPU buffer limit".into());
            }
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("surface-capture-readback"), size, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { texture: target, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(self.config.height) } },
                wgpu::Extent3d { width: self.config.width, height: self.config.height, depth_or_array_layers: 1 },
            );
            self.capture_buffer = Some(buffer);
        }
        if let (Some(timings), Some(frame)) = (&self.gpu_timings, &gpu_frame) {
            timings.resolve(&mut encoder, frame);
        }
        let commands = encoder.finish();
        if let Some(timing) = &mut timing { timing.mark(2); }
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
        let capture_rx = if capture_now {
            let (tx, rx) = std::sync::mpsc::channel();
            self.capture_buffer.as_ref().expect("capture buffer retained").slice(..).map_async(wgpu::MapMode::Read, move |result| { let _ = tx.send(result); });
            Some(rx)
        } else { None };
        if let Some(timing) = &mut timing { timing.mark(3); }
        if let Some(present) = present.take() { present(); }
        if let Some(timing) = &mut timing { timing.mark(4); }
        let validation = pollster::block_on(scope.pop());
        if let Some(rx) = capture_rx {
            if let Err(error) = self.poll_device(wgpu::PollType::wait_indefinitely(), "capture") {
                self.capture_unknown = Some(error.clone());
                return Err(error);
            }
            let mapped = match rx.try_recv() {
                Ok(result) => result,
                Err(error) => {
                    let error = format!("capture map completion unknown: {error}");
                    self.capture_unknown = Some(error.clone());
                    return Err(error);
                }
            };
            let request = self.capture_pending.take().expect("capture request retained");
            let buffer = self.capture_buffer.take().expect("capture buffer retained");
            mapped.map_err(|e| format!("capture map: {e}"))?;
            if let Some(error) = validation { buffer.unmap(); return Err(format!("frame validation: {error}")); }
            if let Err(error) = self.check_error() { buffer.unmap(); return Err(error); }
            let data = match buffer.slice(..).get_mapped_range() {
                Ok(data) => data,
                Err(error) => { buffer.unmap(); return Err(format!("capture mapped range: {error}")); }
            };
            let bgra = matches!(self.config.format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
            let pixels = crate::capture::rgb(&data, self.config.width, self.config.height, bgra);
            drop(data);
            buffer.unmap();
            let pixels = pixels?;
            // The validated render keeps its ordinal even if writing the capture fails.
            self.accepted_render_sequence = render_sequence;
            crate::capture::write_ppm(&request.path, self.config.width, self.config.height, &pixels, self.config.format, render_sequence)?;
            eprintln!("[pion-raytrace] capture path={} size={}x{} format={:?} sequence={render_sequence}", request.path.display(), self.config.width, self.config.height, self.config.format);
        } else {
            if let Some(error) = validation { return Err(format!("frame validation: {error}")); }
            self.check_error()?;
            let status = self.poll_device(wgpu::PollType::Poll, "material frame poll")?;
            self.check_error()?;
            self.material_progress.observed_poll(status);
            self.accepted_render_sequence = render_sequence;
            if let Some(submission) = gpu_submission { submission.accept(); }
            if let Some(timing) = &mut timing { timing.mark(5); }
            if let Some(timings) = &mut self.gpu_timings { timings.poll(); }
        }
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
        #[cfg(test)]
        {
            self.last_optical_passes = [background_dirty, frost_dirty, lens_dirty];
        }
        self.display_dirty = false;
        self.ui_dirty = false;
        self.scene_dirty = false;
        self.geometry_dirty = false;
        self.materials_dirty = false;
        self.ui_lights_upload = None;
        if chat_upload { self.chat_dirty = false; }
        self.accepted_chat_coating = self.chat_coating();
        self.submitted_scene_seconds = self.scene_seconds;
        self.was_moving = moving;
        if !capture_pending {
            if let (Some(stats), Some(timing)) = (&mut self.cpu_timings, timing) {
                stats.record(timing, lens_dirty, moving, (self.config.width, self.config.height));
                if !moving { stats.flush_idle(); }
            }
            if !moving { if let Some(timings) = &mut self.gpu_timings { timings.flush_idle(); } }
        }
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
        let hard_pixels = image_background && self.dot_matrix.as_ref().is_some_and(DotMatrix::is_dawn_procedural);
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
        if let Some(error) = &self.capture_unknown { return Err(error.clone()); }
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

fn phase_step(phase: f64, delta: f64, speed: f32) -> f64 {
    phase + delta.max(0.0)*f64::from(speed)
}
fn accept_media_revision(current: Option<(u64, u64)>, source: u64, sequence: u64) -> Result<bool, String> {
    if source == 0 { return Err("media source zero is reserved for still images".into()); }
    match current {
        Some((owner, _)) if owner != source => Err("media frame belongs to another source".into()),
        Some((_, last)) => Ok(sequence > last),
        None => Ok(true),
    }
}
fn may_reconfigure(status: &wgpu::CurrentSurfaceTexture, attempt: u32) -> bool {
    attempt == 0 && matches!(status, wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost)
}
fn record_error(errors: &Mutex<Option<String>>, message: String) {
    if let Ok(mut error) = errors.lock() { if error.is_none() { *error = Some(message.chars().take(1024).collect()); } }
}
const BACKGROUND_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const REFLECTED_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const GUIDE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
fn validate_lens_limits(limits: &wgpu::Limits, owner: &str) -> Result<(), String> {
    // Optics and resolve each bind the existing three read-only storage buffers.
    if limits.max_storage_buffers_per_shader_stage < 3 {
        return Err(format!("{owner} requires three storage buffers per shader stage"));
    }
    if limits.max_sampled_textures_per_shader_stage < 5 {
        return Err(format!("{owner} requires five sampled textures for Screen composition"));
    }
    // Screen shares eight descriptor-mask atomics, independent of the image budget.
    if limits.max_compute_workgroup_storage_size < 32 {
        return Err(format!("{owner} requires 32 bytes of compute workgroup storage"));
    }
    // Optics and resolve use frame (including chat), lens input, material and style.
    let uniform_bytes = chat_glass::ChatGlass::UNIFORM_SIZE;
    if limits.max_uniform_buffers_per_shader_stage < 4
        || u64::from(limits.max_uniform_buffer_binding_size) < uniform_bytes
        || limits.max_buffer_size < uniform_bytes
    {
        return Err(format!("{owner} requires four uniform buffers per stage and a {uniform_bytes}-byte uniform binding"));
    }
    Ok(())
}

fn startup_optical_size((width, height): (u32, u32), options: &RenderOptions, limits: &wgpu::Limits,
    forced_colors_only: bool) -> Result<Option<(u32, u32)>, String> {
    if forced_colors_only {
        validate_target_size(width, height, limits)?;
        return Ok(None);
    }
    validate_lens_limits(limits, "device")?;
    frame_size(width, height, options, limits).map(Some)
}
fn validate_target_size(width: u32, height: u32, limits: &wgpu::Limits) -> Result<(), String> {
    let max = limits.max_texture_dimension_2d;
    if width == 0 || height == 0 || width > max || height > max { return Err("frame dimensions exceed GPU limits".into()); }
    Ok(())
}
fn frame_size(width: u32, height: u32, options: &RenderOptions, limits: &wgpu::Limits) -> Result<(u32, u32), String> {
    validate_target_size(width, height, limits)?;
    let scaled = |n| ((f64::from(n) * f64::from(options.render_scale)).round() as u32).max(1);
    let size = (scaled(width), scaled(height));
    validate_target_size(size.0, size.1, limits)?;
    frame_image_bytes(size).ok_or("HDR frame image size overflow")?;
    Ok(size)
}
fn frame_image_bytes(size: (u32, u32)) -> Option<u64> {
    let pixels = u64::from(size.0) * u64::from(size.1);
    let stride: u64 = [BACKGROUND_FORMAT, HDR_FORMAT, REFLECTED_FORMAT, GUIDE_FORMAT].iter()
        .map(|format| u64::from(format.block_copy_size(None).expect("frame formats are uncompressed"))).sum();
    // Media input, in-flight allocations and swapchain are additional.
    pixels.checked_mul(stride)?.checked_add(lens::FrostFrame::byte_size(size)?)
}
fn storage<T: Pod + Zeroable>(device: &wgpu::Device, label: &str, data: &[T]) -> Result<wgpu::Buffer, String> {
    let bytes = if data.is_empty() { bytemuck::bytes_of(&T::zeroed()).to_vec() } else { bytemuck::cast_slice(data).to_vec() };
    if bytes.len() as u64 > device.limits().max_storage_buffer_binding_size as u64 { return Err(format!("{label} exceeds storage binding limit")); }
    Ok(device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: &bytes, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST }))
}
impl Optics {
    fn new(device: &wgpu::Device, scene: &Scene, format: wgpu::TextureFormat,
        options: RenderOptions, size: (u32, u32)) -> Result<Self, String> {
        let pipelines = Pipelines { lens: lens::LensPipelines::new(device, format, options),
            alternate_lens: None, frost: lens::FrostPipelines::new(device) };
        let uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("raytrace-uniform"), size: chat_glass::ChatGlass::UNIFORM_SIZE, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let lens_input_uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("lens surface and source"), size: lens::LENS_INPUT_SIZE, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false });
        let ui_material_buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("ui-material"), size: std::mem::size_of::<GpuUiMaterial>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let ui_lights_buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("ui-lights"), size: std::mem::size_of::<GpuUiLight>() as u64, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let ui_style_buffer = device.create_buffer(&wgpu::BufferDescriptor {label:Some("ui optical controls"),size:std::mem::size_of::<GpuUiStyle>() as u64,
            usage:wgpu::BufferUsages::UNIFORM|wgpu::BufferUsages::COPY_DST,mapped_at_creation:false});
        let buffers = SceneBuffers::new(device, scene)?;
        let frame = FrameResources::new(device, &pipelines, &uniform, &lens_input_uniform, &ui_material_buffer,
            &ui_lights_buffer, &ui_style_buffer, &buffers, size, None);
        Ok(Self { pipelines, uniform, lens_input_uniform, ui_style_buffer, ui_material_buffer, ui_lights_buffer,
            ui_lights_capacity: 1, buffers, frame })
    }

    fn optical_group(&self, device: &wgpu::Device, lights: &wgpu::Buffer, media: Option<&wgpu::TextureView>) -> wgpu::BindGroup {
        self.frame.optical_group(device, &self.pipelines.lens, &self.uniform, &self.lens_input_uniform,
            &self.ui_material_buffer, lights, &self.ui_style_buffer, &self.buffers, media)
    }

    fn background_bindings(&self, device: &wgpu::Device, media: Option<&wgpu::TextureView>) -> (wgpu::BindGroup, wgpu::BindGroup) {
        let source = self.frame.frost.source_group(device, &self.pipelines.frost,
            &self.uniform, &self.lens_input_uniform, media.unwrap_or(&self.frame.background_view));
        (source, self.optical_group(device, &self.ui_lights_buffer, media))
    }
}

impl SceneBuffers {
    fn new(device: &wgpu::Device, scene: &Scene) -> Result<Self, String> {
        let mut primitives = scene.primitives.clone();
        // The attachment, sidebar and topbar may register after initial allocation.
        primitives.resize(primitives.len() + 3, GpuPrimitive::zeroed());
        Ok(Self {
            primitives: storage(device, "primitives", &primitives)?,
            accepted_lens_slots: Some(LensPrimitiveSlots::from_primitives(&scene.primitives)),
            materials: storage(device, "materials", &scene.materials)?,
        })
    }
}
fn layout(device: &wgpu::Device, entries: Vec<wgpu::BindGroupLayoutEntry>) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("raytrace-bindings"), entries: &entries })
}
fn entry(binding: u32, visibility: wgpu::ShaderStages, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility, ty, count: None }
}
fn uniform_entry(visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    entry(0, visibility, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: std::num::NonZeroU64::new(std::mem::size_of::<GpuUniforms>() as u64) })
}
fn texture_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    entry(binding, visibility, wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false })
}
fn image_entry(binding: u32, format: wgpu::TextureFormat) -> wgpu::BindGroupLayoutEntry {
    entry(binding, wgpu::ShaderStages::COMPUTE, wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format, view_dimension: wgpu::TextureViewDimension::D2 })
}
fn compute_pipeline(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, module: &wgpu::ShaderModule, name: &str) -> wgpu::ComputePipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(name), bind_group_layouts: &[Some(layout)], immediate_size: 0 });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some(name), layout: Some(&pipeline_layout), module, entry_point: Some(name), compilation_options: Default::default(), cache: None })
}
fn bind(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, resources: Vec<wgpu::BindingResource<'_>>) -> wgpu::BindGroup {
    let entries: Vec<_> = resources.into_iter().enumerate().map(|(binding, resource)| wgpu::BindGroupEntry { binding: binding as u32, resource }).collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("raytrace-resources"), layout, entries: &entries })
}

fn frame_texture(device: &wgpu::Device, label: &str, size: (u32, u32), format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label), size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage, view_formats: &[],
    })
}

impl FrameResources {
    fn new(device: &wgpu::Device, pipelines: &Pipelines, uniform: &wgpu::Buffer, lens_input: &wgpu::Buffer,
        material: &wgpu::Buffer, lights: &wgpu::Buffer, style: &wgpu::Buffer, buffers: &SceneBuffers,
        size: (u32, u32), media: Option<&wgpu::TextureView>) -> Self {
        use wgpu::TextureUsages as Usage;
        let background_texture = frame_texture(device, "native backdrop", size, BACKGROUND_FORMAT, Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING | Usage::COPY_SRC);
        let background_view = background_texture.create_view(&Default::default());
        let source = media.unwrap_or(&background_view);
        let frost = lens::FrostFrame::new(device, &pipelines.frost, size, uniform, lens_input, source);
        let mut outputs = Usage::STORAGE_BINDING | Usage::TEXTURE_BINDING;
        // GPU regression fixtures can seed a sentinel texel to verify that a
        // workgroup really skipped stores, in addition to comparing full output.
        if cfg!(test) { outputs |= Usage::COPY_SRC | Usage::COPY_DST; }
        let hdr = frame_texture(device, "lens HDR", size, HDR_FORMAT,
            outputs | Usage::RENDER_ATTACHMENT | Usage::COPY_DST | Usage::COPY_SRC);
        let reflected = frame_texture(device, "lens reflected", size, REFLECTED_FORMAT, outputs);
        let guide = frame_texture(device, "lens guide", size, GUIDE_FORMAT, outputs | Usage::COPY_SRC | Usage::RENDER_ATTACHMENT);
        let hv = hdr.create_view(&Default::default());
        let rv = reflected.create_view(&Default::default());
        let gv = guide.create_view(&Default::default());
        let lens_optics = pipelines.lens.optical_group(device, uniform, buffers, source, &hv, &rv, &gv,
            lens_input, material, lights, style, &frost);
        let lens_resolve = pipelines.lens.resolve_group(device, uniform, &hv, &gv, &rv,
            lens_input, buffers, material, lights, style);
        Self { lens_optics, lens_resolve, frost, background_texture, background_view,
            background_valid: false, transcript: None, layered: None, hdr, hdr_view: hv,
            #[cfg(test)] reflected,
            reflected_view: rv,
            guide,
            guide_view: gv, size, frost_valid: false,
            lens_valid: false }
    }

    fn optical_group(&self, device: &wgpu::Device, lens: &lens::LensPipelines, uniform: &wgpu::Buffer,
        lens_input: &wgpu::Buffer, material: &wgpu::Buffer, lights: &wgpu::Buffer, style: &wgpu::Buffer,
        buffers: &SceneBuffers, media: Option<&wgpu::TextureView>) -> wgpu::BindGroup {
        lens.optical_group(device, uniform, buffers, media.unwrap_or(&self.background_view),
            &self.hdr_view, &self.reflected_view, &self.guide_view, lens_input, material, lights, style, &self.frost)
    }

    fn resolve_group(&self, device: &wgpu::Device, lens: &lens::LensPipelines, uniform: &wgpu::Buffer,
        lens_input: &wgpu::Buffer, buffers: &SceneBuffers,
        material: &wgpu::Buffer, lights: &wgpu::Buffer, style: &wgpu::Buffer) -> wgpu::BindGroup {
        lens.resolve_group(device, uniform, &self.hdr_view,
            &self.guide_view, &self.reflected_view, lens_input, buffers, material, lights, style)
    }
}

fn compute(encoder: &mut wgpu::CommandEncoder, pipeline: &wgpu::ComputePipeline, group: &wgpu::BindGroup, size: (u32, u32), timestamp_writes: Option<wgpu::ComputePassTimestampWrites<'_>>) {
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("raytrace-compute"), timestamp_writes });
    pass.set_pipeline(pipeline); pass.set_bind_group(0, group, &[]);
    pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lens_cache_retires_for_changed_same_frame_inputs() {
        assert!(!lens_inputs_invalid(true, false, false, false));
        for inputs in [(false, false, false, false), (true, true, false, false),
            (true, false, true, false), (true, false, false, true)] {
            assert!(lens_inputs_invalid(inputs.0, inputs.1, inputs.2, inputs.3));
        }
    }

    #[test]
    fn idle_material_ordinal_only_advances_on_a_queue_empty_observation() {
        let mut progress = MaterialProgress { submit_calls: 1, submit_returns: 1, ..Default::default() };
        progress.observed_poll(wgpu::PollStatus::Poll);
        assert_eq!(progress.last_observed_idle, None);
        progress.observed_poll(wgpu::PollStatus::QueueEmpty);
        progress.submit_calls += 1;
        progress.submit_returns = progress.submit_calls;
        progress.observed_poll(wgpu::PollStatus::Poll);
        assert_eq!(progress.last_observed_idle, Some(1));
    }

    #[test]
    fn primitive_upload_tracks_bvh_indices_and_record_bits() {
        let primitive = |id| GpuPrimitive { data: [0, 0, 0, id], ..GpuPrimitive::zeroed() };
        let mut scene = [primitive(3000), primitive(1000), primitive(3002), primitive(3001), primitive(3003)];
        let accepted = LensPrimitiveSlots::from_primitives(&scene);
        scene[1].a[0] = 0.25;
        let background_only = LensPrimitiveSlots::from_primitives(&scene);
        assert_eq!(background_only.changed_records(Some(&accepted)).count(), 0);

        scene.swap(0, 2);
        scene[4].b[3] = -0.0; // Numerically equal, but a different GPU record.
        let reordered = LensPrimitiveSlots::from_primitives(&scene);
        assert_eq!(reordered.indices(), [2, 3, 0, 4]);
        assert!(reordered.changed_records(Some(&accepted)).map(|(i, p)| (i, p.data[3]))
            .eq([(2, 3000), (0, 3002), (4, 3003)]));
        assert_eq!(reordered.changed_records(None).count(), 4); // Unaccepted writes require a full live-slot refresh.

        let cleared = LensPrimitiveSlots::from_primitives(&scene[..3]);
        assert_eq!(cleared.indices(), [2, u32::MAX, 0, u32::MAX]);
        assert_eq!(cleared.changed_records(Some(&reordered)).count(), 0);
        assert!(reordered.changed_records(Some(&cleared)).map(|(i, _)| i).eq([3, 4]));
    }

    mod lens_preview {
        mod screen_glass { include!("lens_screen_gpu_tests.rs"); }
        mod glass_background_regression { include!("glass_background_regression_tests.rs"); }
        mod reflection_color { include!("lens_reflection_color_gpu_tests.rs"); }
        mod glass_sources { include!("glass_sources_gpu_tests.rs"); include!("layered_performance_gpu_tests.rs"); }
        include!("lens_preview_gpu_tests.rs");

        #[test]
        #[ignore = "explicit headless readback on a hardware Vulkan GPU"]
        fn real_gpu_chat_moves_across_former_band_boundary() {
            use crate::glass_surface::ChatGlassSurface;
            let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
            r.set_composer_visible(false);
            let pixels = media(|x, y| [(17 + 13 * x % 219) as u8, (231 - 3 * y) as u8,
                (19 + 7 * (x + y) % 223) as u8, 255]);
            r.update_media_background(343, 1, W, H, &pixels).unwrap();
            let probe = Probe::new(&r);
            let bare = probe.draw(&mut r, "colored media without chat");
            let back = ChatGlassSurface {
                surface: GlassSurface { x: 10.0, y: 8.0, width: 48.0, height: 42.0,
                    viewport_width: W as f32, viewport_height: H as f32, corner_radius: 4.0 },
                clip: [0.0, 0.0, W as f32, H as f32],
            };
            // At H=64 the old band boundary was at y=16. Move the authored
            // edge across y=16 and its neighboring pixel centers, not the clip.
            let front = |dy: f32| ChatGlassSurface {
                surface: GlassSurface { x: 16.25, y: 16.0 + dy, width: 30.0, height: 22.0,
                    ..back.surface },
                clip: [23.0, 0.0, W as f32, H as f32],
            };
            for (dy, line_id) in [(-0.75, 3163.0), (0.75, 3162.0)] {
                let mut stack = [back; 64];
                stack[63] = front(dy);
                assert_eq!(r.set_chat_glass(&stack), Ok(true));
                let drawn = probe.draw(&mut r, "moving clipped chat");
                assert_eq!(r.last_optical_passes, [false, false, true]);
                assert_eq!(drawn.guide[idx(30, 16)][3], line_id);
                assert_eq!(drawn.guide[idx(30, 24)][3], 3163.0, "last painted wins");
                assert_eq!(drawn.guide[idx(22, 24)][3], 3162.0, "hard clip reveals back");
                assert_ne!(drawn.hdr[idx(30, 24)], bare.hdr[idx(30, 24)]);
                assert_eq!(drawn.hdr[idx(60, 24)], bare.hdr[idx(60, 24)]);
                assert_eq!(r.set_chat_glass(&stack), Ok(false));
                assert!(!r.needs_frame(false));
                assert_eq!(probe.draw(&mut r, "cached chat").bytes, drawn.bytes);
                assert_eq!(r.last_optical_passes, [false; 3]);
                r.optics.as_mut().unwrap().frame.lens_valid = false;
                assert_eq!(probe.draw(&mut r, "fresh same-input optics").bytes, drawn.bytes);
                assert_eq!(r.last_optical_passes, [false, false, true]);
            }
            assert_eq!(r.set_chat_glass(&[]), Ok(true));
            assert_eq!(probe.draw(&mut r, "all descriptors cleared").bytes, bare.bytes);
            assert_eq!(r.last_optical_passes, [false, false, true]);
            finish_hardware_fixture(&r, &errors);
        }
    }

    #[test]
    fn chat_descriptor_uniform_obeys_lens_binding_limits() {
        let bytes = chat_glass::ChatGlass::UNIFORM_SIZE;
        let mut limits = wgpu::Limits {
            max_storage_buffers_per_shader_stage: 3,
            max_uniform_buffers_per_shader_stage: 4,
            max_uniform_buffer_binding_size: bytes,
            max_buffer_size: bytes,
            ..wgpu::Limits::downlevel_defaults()
        };
        assert!(validate_lens_limits(&limits, "test").is_ok());
        limits.max_uniform_buffer_binding_size -= 1;
        assert!(validate_lens_limits(&limits, "test").is_err());
        limits.max_uniform_buffer_binding_size += 1;
        limits.max_buffer_size -= 1;
        assert!(validate_lens_limits(&limits, "test").is_err());
        limits.max_buffer_size += 1;
        limits.max_compute_workgroup_storage_size = 31;
        assert!(validate_lens_limits(&limits, "test").is_err());
        limits.max_compute_workgroup_storage_size += 1;
        assert!(validate_lens_limits(&limits, "test").is_ok());
    }

    fn lens_hardware_fixture(format:wgpu::TextureFormat)->(wgpu::Adapter,Renderer,Arc<Mutex<Vec<String>>>) {
        lens_hardware_fixture_with_options(format, RenderOptions::default())
    }

    pub(super) fn lens_hardware_fixture_with_options(format: wgpu::TextureFormat, options: RenderOptions)
        -> (wgpu::Adapter, Renderer, Arc<Mutex<Vec<String>>>) {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN, ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance, compatible_surface: None,
            force_fallback_adapter: false, ..Default::default()
        })).expect("headless Vulkan adapter unavailable");
        let info = adapter.get_info();
        assert_eq!(info.backend, wgpu::Backend::Vulkan);
        assert_ne!(info.device_type, wgpu::DeviceType::Cpu, "software GPU rejected: {info:?}");
        let limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("media reflection regression"), required_features: adapter.features() & wgpu::Features::TIMESTAMP_QUERY,
            required_limits: limits, ..Default::default()
        })).expect("hardware Vulkan device unavailable");
        let errors = Arc::new(Mutex::new(Vec::new()));
        let report = errors.clone();
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| report.lock().unwrap().push(error.to_string())));
        let report = errors.clone();
        device.set_device_lost_callback(move |reason, message| {
            if reason != wgpu::DeviceLostReason::Destroyed { report.lock().unwrap().push(format!("device lost {reason:?}: {message}")); }
        });
        let renderer = pollster::block_on(Renderer::new_shared(&adapter, device, queue, 128, 64, format,
            options, false))
            .expect("renderer GPU requirements unavailable");
        (adapter,renderer,errors)
    }

    pub(super) fn finish_hardware_fixture(owner: &Renderer, errors: &Mutex<Vec<String>>) {
        match owner.finish() {
            Ok(None) => assert!(errors.lock().unwrap().is_empty()),
            Ok(Some(e)) => panic!("GPU error after confirmed completion: {e}"),
            Err(e) => {
                eprintln!("hardware fixture completion unknown; retaining device/queue: {e}");
                loop { std::thread::park(); }
            }
        }
    }

    #[test]
    #[ignore = "requires an explicitly authorized non-CPU Vulkan GPU"]
    fn real_gpu_media_frame_replacement_and_display_encoding() {
        for format in [wgpu::TextureFormat::Rgba8UnormSrgb, wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Bgra8UnormSrgb, wgpu::TextureFormat::Bgra8Unorm] {
            let (_, mut r, errors) = lens_hardware_fixture(format);
            r.apply_panel_edit(crate::panel::PanelEdit::scalar(crate::panel::Control::Sharpen, 0.0)).unwrap();
            r.resize(64, 32).unwrap();
            let target = frame_texture(&r.device, "media display regression", (64, 32), format,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
            let view = target.create_view(&Default::default());
            let buffer = r.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("media display readback"), size: 256 * 32,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false,
            });
            for (sequence, color) in [(1, [32u8, 128, 224, 255]), (2, [224, 96, 48, 255])] {
                assert!(r.update_media_background(1, sequence, 2, 1, &color.repeat(2)).unwrap());
                assert!(r.needs_frame(false));
                if let Err(error) = r.render_into(false, &crate::panel::PanelDraw::default(), 1.0, false, &target, &view) {
                    finish_hardware_fixture(&r, &errors);
                    panic!("media display: {error}");
                }
                let scope = r.device.push_error_scope(wgpu::ErrorFilter::Validation);
                let mut encoder = r.device.create_command_encoder(&Default::default());
                encoder.copy_texture_to_buffer(
                    wgpu::TexelCopyTextureInfo { texture: &target, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                    wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: Some(32) } },
                    wgpu::Extent3d { width: 64, height: 32, depth_or_array_layers: 1 },
                );
                r.queue.submit([encoder.finish()]);
                let (tx, rx) = std::sync::mpsc::channel();
                buffer.map_async(wgpu::MapMode::Read, .., move |result| { let _ = tx.send(result); });
                finish_hardware_fixture(&r, &errors);
                match rx.try_recv() {
                    Ok(result) => result.unwrap(),
                    Err(error) => {
                        eprintln!("media readback map completion unknown; retaining resources: {error}");
                        loop { std::thread::park(); }
                    }
                }
                assert!(pollster::block_on(scope.pop()).is_none());
                let data = buffer.get_mapped_range(..).unwrap();
                let bgra = matches!(format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
                let pixels = crate::capture::rgb(&data, 64, 32, bgra).unwrap();
                drop(data);
                buffer.unmap();
                for (actual, expected) in pixels[..3].iter().zip(color) {
                    assert!(actual.abs_diff(expected) <= 2, "{format:?}: {:?} vs {color:?}", &pixels[..3]);
                }
                assert!(!r.needs_frame(false));
            }
        }
    }

    #[test]
    #[ignore = "requires an explicitly authorized non-CPU Vulkan GPU"]
    fn real_gpu_display_edits_reuse_lens_cache() {
        use crate::panel::{Control::*, PanelDraw, PanelEdit};
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let options = RenderOptions::default();
        let (_, mut r, errors) = lens_hardware_fixture_with_options(format, options);
        let target = frame_texture(&r.device, "display dirty regression", (128, 64), format,
            wgpu::TextureUsages::RENDER_ATTACHMENT);
        let view = target.create_view(&Default::default());
        let render = |r: &mut Renderer, forced| {
            let result = r.render_into(false, &PanelDraw::default(), 1.0, forced, &target, &view);
            finish_hardware_fixture(r, &errors);
            result.unwrap();
        };
        render(&mut r, false);
        assert_eq!(r.last_optical_passes, [true; 3]);
        assert!(!r.needs_frame(false));
        for (control, value) in [(Exposure, 1.0), (Sharpen, 0.0), (AaStrength, 0.5),
            (AaThreshold, 0.125), (AaRadius, 1.5), (GlassRed, 0.25), (Opacity, 0.5)] {
            let edit = PanelEdit::scalar(control, value);
            r.apply_panel_edit(edit).unwrap();
            assert!(r.needs_frame(false));
            render(&mut r, false);
            // The skipped lens pass is the sole writer of the HDR, reflection and guide.
            assert_eq!(r.last_optical_passes, [false; 3], "{}", control.key());
            assert!(!r.needs_frame(false));
            r.apply_panel_edit(edit).unwrap();
            assert!(!r.needs_frame(false));
        }
        r.apply_panel_edit(PanelEdit::scalar(Target, 1.0)).unwrap();
        r.apply_panel_edit(PanelEdit::scalar(Opacity, 0.75)).unwrap();
        render(&mut r, false);
        assert_eq!(r.last_optical_passes, [false; 3]);
        r.apply_panel_edit(PanelEdit::scalar(Defaults, 0.0)).unwrap();
        assert!(r.needs_frame(false));
        render(&mut r, false);
        assert_eq!(r.last_optical_passes, [false; 3]);
        r.apply_panel_edit(PanelEdit::scalar(Target, 0.0)).unwrap();
        r.apply_panel_edit(PanelEdit::scalar(AntiAlias, 0.0)).unwrap();
        render(&mut r, false);
        assert_eq!(r.last_optical_passes, [false; 3]);
        r.set_image_background(2, 1, &[32, 128, 224, 255].repeat(2)).unwrap();
        render(&mut r, false);
        assert_eq!(r.last_optical_passes, [false, true, true]);
        r.apply_panel_edit(PanelEdit::scalar(AntiAlias, 1.0)).unwrap();
        assert!(r.needs_frame(false));
        render(&mut r, false);
        assert_eq!(r.last_optical_passes, [false; 3]);
        assert!(!r.needs_frame(false));
        r.apply_panel_edit(PanelEdit::scalar(Exposure, 0.0)).unwrap();
        render(&mut r, true);
        assert!(r.display_dirty);
        render(&mut r, false);
        assert_eq!(r.last_optical_passes, [false, false, true]);
        assert!(!r.needs_frame(false));

        // At a fixed wallpaper time each switch still refreshes lens, but
        // leaves the accepted backdrop pyramid in place in either direction.
        r.set_dawn_procedural_background(619).unwrap();
        render(&mut r, false);
        assert_eq!(r.last_optical_passes, [true; 3]);

        for (control, value) in [(GlassReflections, 0.0), (UiLights, 0.0),
            (UiLights, 1.0), (GlassReflections, 1.0), (BlurQuality, 3.0), (BlurQuality, 2.0)] {
            r.apply_panel_edit(PanelEdit::scalar(control, value)).unwrap();
            render(&mut r, false);
            assert_eq!(r.last_optical_passes, [false, false, true], "{}", control.key());
        }
        r.set_dawn_procedural_seed(620).unwrap();
        r.apply_panel_edit(PanelEdit::scalar(GlassReflections, 0.0)).unwrap();
        render(&mut r, false);
        assert_eq!(r.last_optical_passes, [true; 3], "switch must not revive invalid Frost");
    }

    #[test]
    fn media_revision_rejects_foreign_and_stale_frames() {
        assert!(accept_media_revision(None, 1, 0).unwrap());
        assert!(accept_media_revision(None, 0, 0).is_err());
        assert!(accept_media_revision(Some((0, 0)), 1, 1).is_err());
        assert!(accept_media_revision(Some((1, 4)), 2, 5).is_err());
        assert!(!accept_media_revision(Some((1, 4)), 1, 4).unwrap());
        assert!(!accept_media_revision(Some((1, 4)), 1, 3).unwrap());
        assert!(accept_media_revision(Some((1, 4)), 1, 5).unwrap());
    }
    #[test]
    fn speed_changes_settle_prior_interval_and_resume_without_replay() {
        let phase = phase_step(0.0, 2.0, 1.0);
        assert_eq!(phase, 2.0);
        assert_eq!(phase_step(phase, 1.0, 3.0), 5.0);
        let frozen = phase_step(phase, 12.0, 0.0);
        assert_eq!(frozen, phase);
        assert_eq!(phase_step(frozen, 1.0, 0.5), 2.5);
        let source = include_str!("window.rs");
        let apply = source.split("fn apply_edit").nth(1).unwrap().split("fn cancel_panel").next().unwrap();
        assert!(apply.find("self.settle_clock()").unwrap() < apply.find("r.apply_panel_edit").unwrap());
    }
    #[test]
    fn stale_surface_recovery_is_bounded() {
        assert!(may_reconfigure(&wgpu::CurrentSurfaceTexture::Outdated, 0));
        assert!(may_reconfigure(&wgpu::CurrentSurfaceTexture::Lost, 0));
        assert!(!may_reconfigure(&wgpu::CurrentSurfaceTexture::Outdated, 1));
        assert!(!may_reconfigure(&wgpu::CurrentSurfaceTexture::Timeout, 0));
        assert!(!may_reconfigure(&wgpu::CurrentSurfaceTexture::Occluded, 0));
        assert!(!may_reconfigure(&wgpu::CurrentSurfaceTexture::Validation, 0));
    }
    #[test]
    fn backdrop_and_frost_precede_optics_and_commit_after_validation() {
        let source = include_str!("renderer.rs");
        let render = source.split("fn render_target(").nth(1).unwrap().split("fn write_uniforms(").next().unwrap();
        let order = ["dots.encode(", "wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)", ".frost.encode(",
            "&optics.pipelines.lens.compute", "raytrace-resolve",
            "optics.frame.background_valid = false", "self.queue.submit(Some(commands))",
            "self.poll_device(wgpu::PollType::Poll, \"material frame poll\")", "dots.accept(",
            "optics.frame.background_valid = true", "optics.frame.frost_valid = true"];
        for pair in order.windows(2) { assert!(render.find(pair[0]).unwrap() < render.find(pair[1]).unwrap()); }
    }

    #[test]
    fn forced_colors_startup_has_no_optical_frame() {
        let options = RenderOptions::default();
        let limits = wgpu::Limits { max_texture_dimension_2d: 16384, max_compute_workgroup_storage_size: 0,
            ..wgpu::Limits::downlevel_defaults() };
        let size = (1714, 1382);
        for glass_reflections in [false, true] {
            for ui_lights in [false, true] {
                let options = RenderOptions { glass_reflections, ui_lights, ..options };
                assert_eq!(startup_optical_size(size, &options, &limits, true), Ok(None));
            }
        }
        assert!(startup_optical_size(size, &options, &limits, false).is_err());
        let limits = wgpu::Limits { max_compute_workgroup_storage_size: 7, ..limits };
        assert!(startup_optical_size(size, &options, &limits, false).is_err());
        let limits = wgpu::Limits { max_compute_workgroup_storage_size: 8, ..limits };
        assert_eq!(startup_optical_size(size, &options, &limits, false), Ok(Some(size)));
        assert!(startup_optical_size((16384, 16384), &options, &limits, false).is_err());
        assert_eq!(startup_optical_size((16384, 16384), &options, &limits, true), Ok(None));
        assert!(startup_optical_size((16385, 1382), &options, &limits, true).is_err());
        assert!(startup_optical_size((0, 1382), &options, &limits, true).is_err());
    }

    #[test]
    fn active_display_defaults() {
        let defaults = crate::panel::PanelValues::default();
        assert_eq!(defaults.reflection_strength, 0.4);
        assert_eq!(defaults.reflection_roughness, 0.1);
        assert_eq!(defaults.background_blur, 0.0);
        assert_eq!(defaults.glass_opacity, 0.0);
        assert_eq!(defaults.sharpen, 2.0);
        assert_eq!(defaults.glass_edge_width, crate::scene::GLASS_EDGE_WIDTH_DEFAULT);
    }

    #[test]
    fn options_and_device_dimensions() {
        let limits = wgpu::Limits::downlevel_defaults();
        let options = RenderOptions::default();
        assert!(options.validate().is_ok());
        assert_eq!(frame_size(1280, 800, &options, &limits).unwrap(), (1280, 800));
        assert!(frame_size(0, 800, &options, &limits).is_err());
        assert!(RenderOptions { render_scale: f32::NAN, ..options }.validate().is_err());
        let mut large = limits;
        large.max_texture_dimension_2d = 16384;
        assert_eq!(frame_size(16384, 16384, &options, &large).unwrap(), (16384, 16384));
        for render_scale in [0.125, 2.0] {
            let scaled = RenderOptions { render_scale, ..options };
            assert!(scaled.validate().is_ok());
            assert!(frame_size(1280, 800, &scaled, &large).is_ok());
        }
        assert!(frame_size(16384, 16384, &RenderOptions { render_scale: 2.0, ..options }, &large).is_err());
        assert!(frame_size(3840, 2160, &options, &large).is_ok());
        let half = RenderOptions { render_scale: 0.5, ..RenderOptions::default() };
        assert_eq!(frame_size(1280, 800, &half, &large).unwrap(), (640, 400));
    }

    #[test]
    fn frame_image_accounting_keeps_overflow_detection_without_policy_ceiling() {
        let size = (4360, 4280);
        let wall = lens::FrostFrame::byte_size(size).unwrap();
        let base = frame_image_bytes(size).unwrap();
        assert_eq!(base, u64::from(size.0) * u64::from(size.1) * 40 + wall);
        assert!(base.checked_add(u64::MAX).is_none());
        assert_eq!(ReplayFrost::Lower.byte_size(size), Some(wall));
        assert_eq!(ReplayFrost::Topbar.byte_size(size), Some(wall));
        assert_eq!(ReplayFrost::Both.byte_size(size), Some(wall * 2));
        assert_eq!(frame_image_bytes((u32::MAX, u32::MAX)), None);
    }

    #[test]
    fn wall_frost_tracks_background_and_validity_for_every_effect_pair() {
        for glass_reflections in [false, true] {
            for ui_lights in [false, true] {
                assert!(RenderOptions { glass_reflections, ui_lights, ..Default::default() }.validate().is_ok());
                assert!(!needs_frost_dispatch(false, true));
                assert!(needs_frost_dispatch(true, true));
                assert!(needs_frost_dispatch(false, false));
                assert!(lens_inputs_invalid(true, false, needs_frost_dispatch(true, true), false));
            }
        }
    }
}
