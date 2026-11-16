//! Explicit standalone Vulkan owner; all pixels remain on this GPU device.
use std::{sync::{Arc, Mutex}, time::Instant};
use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;
use crate::{gpu_types::*, interaction::{Interaction, world_from_uv}, temporal::{history_plan, DYNAMIC_HISTORY_PATHS}, quality::{TraceQuality, DEFAULT_STATIC_SAMPLES}, antialias::AntiAliasing, scene::{Scene, SceneParameters, GLASS_REFLECTANCE_MIN, GLASS_REFLECTANCE_MAX, GLASS_ROUGHNESS_MIN, GLASS_ROUGHNESS_MAX, GLASS_EDGE_WIDTH_MIN, GLASS_EDGE_WIDTH_MAX}};

#[derive(Clone, Copy, Debug)]
pub struct RenderOptions {
    pub render_scale: f32,
    pub max_samples: u32,
    pub max_bounces: u32,
}
impl Default for RenderOptions {
    fn default() -> Self { Self { render_scale: 1.0, max_samples: DEFAULT_STATIC_SAMPLES, max_bounces: 6 } }
}
impl RenderOptions {
    pub fn validate(&self) -> Result<(), String> {
        if !self.render_scale.is_finite() || !(0.25..=1.0).contains(&self.render_scale)
            || !(1..=4096).contains(&self.max_samples) || !(1..=12).contains(&self.max_bounces) {
            return Err("expected scale 0.25..1, samples 1..4096, bounces 1..12".into());
        }
        Ok(())
    }
}

struct Pipelines {
    trace: wgpu::ComputePipeline,
    seed: wgpu::ComputePipeline,
    optical_guide: wgpu::ComputePipeline,
    trace_stack_capacity: u32,
    trace_layout: wgpu::BindGroupLayout,
    bloom_layout: wgpu::BindGroupLayout,
    glow_layout: wgpu::BindGroupLayout,
    extract: wgpu::ComputePipeline,
    horizontal: wgpu::ComputePipeline,
    vertical: wgpu::ComputePipeline,
    resolve: wgpu::RenderPipeline,
    resolve_layout: wgpu::BindGroupLayout,
    glass_layout: wgpu::BindGroupLayout,
    background_downsample: wgpu::ComputePipeline,
    background_h: wgpu::ComputePipeline,
    background_v: wgpu::ComputePipeline,
    composite: wgpu::ComputePipeline,
    denoise_layout: wgpu::BindGroupLayout,
    filter_small: wgpu::ComputePipeline,
    filter_wide: wgpu::ComputePipeline,
}
struct GpuFog {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    volume: crate::volume::FogVolume,
    density: Vec<crate::volume::FogDensity>,
    flow: crate::fog_flow::FogFlow,
    clock: crate::fog_flow_clock::FlowClock,
}
struct SceneBuffers {
    fog: GpuFog,
    primitives: wgpu::Buffer,
    nodes: wgpu::Buffer,
    materials: wgpu::Buffer,
    lights: wgpu::Buffer,
}
struct FrameResources {
    background: crate::background::Background,
    // Keep explicit texture owners together with the views/bind groups.
    _history: [wgpu::Texture; 2],
    _guides: [wgpu::Texture; 2],
    _reflection: [wgpu::Texture; 2],
    _composite: wgpu::Texture,
    _filtered: [wgpu::Texture; 2],
    _bloom: [wgpu::Texture; 3],
    trace: [wgpu::BindGroup; 2],
    denoise_first: [wgpu::BindGroup; 2],
    denoise_second: [wgpu::BindGroup; 2],
    background_downsample: [wgpu::BindGroup; 2],
    background_h: wgpu::BindGroup,
    background_v: wgpu::BindGroup,
    composite: [wgpu::BindGroup; 2],
    extract: wgpu::BindGroup,
    horizontal: wgpu::BindGroup,
    vertical: wgpu::BindGroup,
    resolve: [wgpu::BindGroup; 2],
    size: (u32, u32),
    half: (u32, u32),
}

pub struct Renderer {
    surface: Option<wgpu::Surface<'static>>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipelines: Pipelines,
    uniform: wgpu::Buffer,
    hybrid_uniform: wgpu::Buffer,
    ui_material_buffer: wgpu::Buffer,
    ui_material_snapshot: crate::ui_material::UiMaterialSnapshot,
    ui_dirty: bool,
    glow_profile: wgpu::Buffer,
    glow_ramp: pion_ui::ScalarRamp,
    scene: Scene,
    buffers: SceneBuffers,
    frame: FrameResources,
    errors: Arc<Mutex<Option<String>>>,
    options: RenderOptions,
    samples: u32,
    glass: bool,
    bloom: bool,
    exposure_ev: f32,
    reflection_strength: f32,
    glass_roughness: f32,
    background_blur: f32,
    glass_edge_width: f32,
    glass_surface: Option<crate::glass_surface::GlassSurface>,
    glass_color: [f32; 3],
    glass_opacity: f32,
    sharpen: f32,
    geometry_dirty: bool,
    background_geometry_dirty: bool,
    panel_gpu: Option<crate::panel_gpu::PanelGpu>,
    image_background: Option<crate::image_background::ImageBackground>,
    media_revision: Option<(u64, u64)>,
    materials_dirty: bool,
    fog_dirty: bool,
    interaction: Interaction,
    scene_seconds: f64,
    submitted_scene_seconds: f64,
    source_seconds: f64,
    aa: AntiAliasing,
    scene_dirty: bool,
    last_history: usize,
    live_budget: u32,
    denoise: bool,
    quality: TraceQuality,
    was_moving: bool,
    trace_sequence: u32,
    last_trace_time: Option<Instant>,
    capture_supported: bool,
    capture_pending: Option<crate::capture::CaptureOptions>,
    capture_buffer: Option<wgpu::Buffer>,
    capture_unknown: Option<String>,
    capture_requested: bool,
    cpu_timings: Option<crate::cpu_timings::CpuTimings>,
    gpu_timings: Option<crate::gpu_timings::GpuTimings>,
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
        let report = errors.clone();
        device.set_device_lost_callback(move |reason, message| { if reason != wgpu::DeviceLostReason::Destroyed { record_error(&report, format!("device lost ({reason:?}): {message}")); } });
        let caps = surface.get_capabilities(&adapter);
        let format = [wgpu::TextureFormat::Bgra8UnormSrgb, wgpu::TextureFormat::Rgba8UnormSrgb, wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Rgba8Unorm].into_iter().find(|format| caps.formats.contains(format)).ok_or("surface has no supported SDR 8-bit color format")?;
        if !caps.present_modes.contains(&wgpu::PresentMode::Fifo) { return Err("FIFO presentation unavailable".into()); }
        let mut config = surface.get_default_config(&adapter, width.max(1), height.max(1)).ok_or("surface configuration unavailable")?;
        config.format = format;
        config.present_mode = wgpu::PresentMode::Fifo;
        config.desired_maximum_frame_latency = 2;
        config.alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) { wgpu::CompositeAlphaMode::Opaque } else { *caps.alpha_modes.first().ok_or("surface alpha mode unavailable")? };
        let capture_supported = caps.usages.contains(wgpu::TextureUsages::COPY_SRC);
        Self::initialize(Some(surface), device, queue, config, options, diagnostics, errors, capture_supported, info).await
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
        let fog_features = adapter.get_texture_format_features(wgpu::TextureFormat::Rgba16Float);
        if !fog_features.flags.contains(wgpu::TextureFormatFeatureFlags::FILTERABLE)
            || !fog_features.allowed_usages.contains(wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT) {
            return Err("filterable Rgba16Float fog volume unavailable".into());
        }
        let limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        if limits.max_texture_dimension_3d < 80 {
            return Err("3D fog volume dimensions unavailable".into());
        }
        Ok(())
    }
    pub async fn new_shared(adapter: &wgpu::Adapter, device: wgpu::Device, queue: wgpu::Queue, width: u32, height: u32, format: wgpu::TextureFormat, options: RenderOptions, diagnostics: bool) -> Result<Self, String> {
        options.validate()?;
        Self::validate_adapter(adapter)?;
        if device.limits().max_texture_dimension_3d < 80 { return Err("3D fog volume dimensions unavailable".into()); }
        if !adapter.get_texture_format_features(format).allowed_usages.contains(wgpu::TextureUsages::RENDER_ATTACHMENT) { return Err("target format unavailable for rendering".into()); }
        let config = wgpu::SurfaceConfiguration { usage: wgpu::TextureUsages::RENDER_ATTACHMENT, format, color_space: wgpu::SurfaceColorSpace::Auto, width, height, present_mode: wgpu::PresentMode::Fifo, desired_maximum_frame_latency: 2, alpha_mode: wgpu::CompositeAlphaMode::Auto, view_formats: vec![] };
        Self::initialize(None, device, queue, config, options, diagnostics, Arc::new(Mutex::new(None)), false, adapter.get_info()).await
    }
    async fn initialize(surface: Option<wgpu::Surface<'static>>, device: wgpu::Device, queue: wgpu::Queue, config: wgpu::SurfaceConfiguration, options: RenderOptions, diagnostics: bool, errors: Arc<Mutex<Option<String>>>, capture_supported: bool, info: wgpu::AdapterInfo) -> Result<Self, String> {
        let format = config.format;
        let size = frame_size(config.width, config.height, &options, &device.limits())?;
        let scene = Scene::reference(true);
        scene.validate()?;
        let scene_depth = scene.required_bvh_stack();
        let trace_stack_capacity = scene_depth;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        if let Some(surface) = &surface { surface.configure(&device, &config); }
        let pipelines = Pipelines::new(&device, format, trace_stack_capacity);
        let uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("raytrace-uniform"), size: std::mem::size_of::<GpuUniforms>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let buffers = SceneBuffers::new(&device, &queue, &scene)?;
        let hybrid_uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("hybrid-region"), size: 16, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let ui_material_buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("ui-material"), size: 64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let glow_ramp = crate::ramps::RampSet::default().glow;
        let glow_profile = storage(&device, "glow-ramp", &crate::glow_ramp::samples(&glow_ramp))?;
        let frame = FrameResources::new(&device, &pipelines, &uniform, &hybrid_uniform, &ui_material_buffer, &buffers, &glow_profile, &scene, size)?;
        let gpu_timings = (diagnostics && device.features().contains(wgpu::Features::TIMESTAMP_QUERY))
            .then(|| crate::gpu_timings::GpuTimings::new(&device, &queue));
        if let Some(error) = scope.pop().await { return Err(format!("GPU initialization validation: {error}")); }
        eprintln!("[pion-raytrace] {:?} {:?}; {} primitives; GPU shader BVH, no hardware ray-query feature", info.backend, info.device_type, scene.primitives.len());
        if diagnostics { eprintln!("[pion-raytrace] trace stack capacity {trace_stack_capacity}; scene BVH depth {scene_depth}"); }
        let defaults = crate::panel::PanelValues::default();
        Ok(Self { surface, device, queue, config, pipelines, uniform, hybrid_uniform, ui_material_buffer, ui_material_snapshot: Default::default(), ui_dirty: false, glow_profile, glow_ramp, scene, buffers, frame, errors, options, samples: 0, glass: defaults.glass, bloom: defaults.bloom, exposure_ev: defaults.exposure, reflection_strength: defaults.reflection_strength, glass_roughness: defaults.reflection_roughness, background_blur: defaults.background_blur, glass_edge_width: defaults.glass_edge_width, glass_surface: None, glass_color: defaults.glass_color, glass_opacity: defaults.glass_opacity, sharpen: defaults.sharpen, geometry_dirty: false, background_geometry_dirty: false, panel_gpu: None, image_background: None, media_revision: None, materials_dirty: false, fog_dirty: false,
            interaction: Interaction::default(), scene_seconds: 0.0, submitted_scene_seconds: 0.0,
            source_seconds: 0.0, aa: AntiAliasing::default(), scene_dirty: false, last_history: 1, live_budget: 0,
            denoise: defaults.denoise, quality: TraceQuality::default(), was_moving: false, trace_sequence: 0, last_trace_time: None,
            capture_supported, capture_pending: None,
            capture_buffer: None, capture_unknown: None, capture_requested: false,
            cpu_timings: diagnostics.then(crate::cpu_timings::CpuTimings::default), gpu_timings })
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
        let size = frame_size(width, height, &self.options, &self.device.limits())?;
        if (self.config.width, self.config.height) == (width, height) { return Ok(()); }
        self.check_error()?;
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let frame = FrameResources::new(&self.device, &self.pipelines, &self.uniform, &self.hybrid_uniform, &self.ui_material_buffer, &self.buffers, &self.glow_profile, &self.scene, size);
        let mut config = self.config.clone();
        config.width = width; config.height = height;
        if frame.is_ok() { if let Some(surface) = &self.surface { surface.configure(&self.device, &config); } }
        let validation = pollster::block_on(scope.pop());
        let frame = frame?;
        if let Some(error) = validation { return Err(format!("resize validation: {error}")); }
        self.end_drag(false);
        self.config = config;
        self.frame = frame;
        self.background_geometry_dirty = false;
        self.last_history = 1;
        self.reset_samples();
        Ok(())
    }
    fn glass_visible(&self) -> bool { self.glass && crate::hybrid_region::glass_region(&self.scene, self.frame.size).is_some() }
    pub fn needs_samples(&self) -> bool { self.glass_visible() && self.samples < self.options.max_samples }
    pub fn needs_frame(&self, moving: bool) -> bool { needs_trace(moving, self.was_moving, if self.glass_visible() { self.samples } else { self.options.max_samples }, self.options.max_samples) || self.ui_dirty || self.geometry_dirty || self.frame.background.is_dirty() || (self.image_background.is_none() && self.buffers.fog.clock.plan(self.scene_seconds).is_some()) }
    pub fn sample_count(&self) -> u32 { self.samples }
    pub fn reset_samples(&mut self) { self.samples = 0; }
    pub fn panel_values(&self, paused: bool) -> crate::panel::PanelValues {
        crate::panel::PanelValues { ramps: crate::ramps::RampSet { scene: self.scene.ramps, glow: self.glow_ramp }, paused, glass: self.glass, glass_edge_width: self.glass_edge_width, glass_color: self.glass_color,
            glass_opacity: self.glass_opacity, sharpen: self.sharpen, reflection_strength: self.reflection_strength,
            reflection_roughness: self.glass_roughness, background_blur: self.background_blur,
            bloom: self.bloom, denoise: self.denoise, exposure: self.exposure_ev,
            glass_samples: self.quality.glass_samples(), roulette: self.quality.roulette_enabled(), roulette_start: self.quality.roulette_start(), roulette_variance: self.quality.roulette_variance(),
            curve_brightness: self.scene.parameters.curve_brightness, curve_width: self.scene.parameters.curve_width,
            curve_saturation: self.scene.parameters.curve_saturation, particle_brightness: self.scene.parameters.particle_brightness,
            particle_size: self.scene.parameters.particle_size, particle_saturation: self.scene.parameters.particle_saturation,
            motion_speed: self.scene.parameters.motion_speed, anti_alias: self.aa.enabled, aa_samples: self.aa.samples,
            aa_strength: self.aa.strength, aa_threshold: self.aa.threshold, aa_radius: self.aa.radius }
    }
    pub fn apply_panel_edit(&mut self, edit: crate::panel::PanelEdit) -> Result<(), String> {
        use crate::panel::Control;
        if let Some(target) = edit.control.ramp_target() {
            let ramp = edit.ramp.filter(pion_ui::ScalarRamp::validate).ok_or("invalid Ramp payload")?;
            if target == crate::ramps::RampTarget::Glow {
                if self.glow_ramp != ramp {
                    self.glow_ramp = ramp;
                    self.queue.write_buffer(&self.glow_profile, 0, bytemuck::cast_slice(&crate::glow_ramp::samples(&ramp)));
                }
            } else {
                let mut ramps = self.scene.ramps;
                if ramps.set(target, ramp) && self.scene.set_ramps(ramps) {
                    self.geometry_dirty = true; self.background_geometry_dirty = true; self.materials_dirty = true; self.fog_dirty = true; self.reset_samples();
                }
            }
            return Ok(());
        }
        if edit.ramp.is_some() { return Err("Ramp payload requires its typed target".into()); }
        let value = edit.value;
        if !value.is_finite() { return Err("panel value must be finite".into()); }
        let boolean = || match value { 0.0 => Ok(false), 1.0 => Ok(true), _ => Err("panel boolean must be 0 or 1".to_string()) };
        match edit.control {
            Control::CurveBrightnessRamp | Control::CurveWidthRamp | Control::CurveSaturationRamp | Control::ParticleBrightnessRamp | Control::ParticleSizeRamp | Control::ParticleSaturationRamp | Control::GlowRamp => return Err("Ramp payload requires its typed target".into()),
            Control::Paused => { boolean()?; }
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
                let previous = self.scene.parameters;
                if self.scene.set_parameters(parameters) {
                    let mut lighting = self.scene.parameters;
                    lighting.motion_speed = previous.motion_speed;
                    if lighting != previous {
                        self.geometry_dirty = true; self.background_geometry_dirty = true; self.materials_dirty = true; self.fog_dirty = true;
                    }
                    self.reset_samples();
                }
            }
            Control::AntiAlias => { if self.aa.set_enabled(boolean()?) { self.frame.background.invalidate(); self.reset_samples(); } }
            Control::AaSamples => {
                if value.fract() != 0.0 || !(1.0..=16.0).contains(&value) { return Err("glass accumulation step must be an integer from 1 to 16".into()); }
                if self.aa.set_samples(value as u32) { self.reset_samples(); }
            }
            Control::AaStrength => { self.aa.set_strength(value.clamp(0.0, 1.0)); }
            Control::AaThreshold => { self.aa.set_threshold(value.clamp(0.01, 0.25)); }
            Control::AaRadius => { self.aa.set_radius(value.clamp(0.5, 2.0)); }
            Control::Glass => { if boolean()? != self.glass { self.toggle_glass()?; } }
            Control::EdgeWidth => {
                let next = value.clamp(GLASS_EDGE_WIDTH_MIN, GLASS_EDGE_WIDTH_MAX);
                if self.glass_edge_width != next {
                    self.glass_edge_width = next;
                    self.geometry_dirty |= self.scene.set_glass_edge_width(next);
                    if self.glass { if let Some(surface) = self.glass_surface { self.geometry_dirty |= self.scene.set_glass_surface(surface, next)?; } }
                    self.reset_samples();
                }
            }
            Control::GlassRed | Control::GlassGreen | Control::GlassBlue => {
                let channel = match edit.control { Control::GlassRed => 0, Control::GlassGreen => 1, _ => 2 };
                let mut next = self.glass_color;
                next[channel] = value.clamp(0.0, 1.0);
                if self.glass_color != next {
                    self.glass_color = next;
                }
            }
            Control::Opacity => {
                let next = value.clamp(0.0, 1.0);
                if self.glass_opacity != next {
                    self.glass_opacity = next;
                }
            }
            // Resolve-only display control; retain the original HDR history.
            Control::Sharpen => self.sharpen = value.clamp(0.0, 10.0),
            Control::ReflectionStrength => {
                let next = value.clamp(GLASS_REFLECTANCE_MIN, GLASS_REFLECTANCE_MAX);
                if self.reflection_strength != next {
                    self.reflection_strength = next;
                    self.materials_dirty |= self.scene.set_glass_reflectance(next);
                    self.reset_samples();
                }
            }
            Control::ReflectionRoughness => {
                let next = value.clamp(GLASS_ROUGHNESS_MIN, GLASS_ROUGHNESS_MAX);
                if self.glass_roughness != next {
                    self.glass_roughness = next;
                    self.materials_dirty |= self.scene.set_glass_roughness(next);
                    self.reset_samples();
                }
            }
            Control::BackgroundBlur => self.background_blur = value.clamp(0.0, 1.0),
            Control::Bloom => self.bloom = boolean()?,
            Control::Denoise => { let next = boolean()?; if next != self.denoise {
                self.denoise = next;
                // Static F32 histories remain exact; moving EMA policy changes retire history.
                if self.was_moving { self.reset_samples(); }
            } }
            Control::Exposure => self.exposure_ev = value.clamp(-6.0, 6.0),
            Control::GlassSamples => {
                if value.fract() != 0.0 || !(1.0..=512.0).contains(&value) { return Err("glass paths per pixel/frame must be an integer from 1 to 512".into()); }
                if self.quality.set_samples(value as u32) { self.reset_samples(); }
            }
            Control::Roulette => { if self.quality.set_roulette_enabled(boolean()?) { self.reset_samples(); } }
            Control::RouletteStart => {
                if value.fract() != 0.0 || !(1.0..=12.0).contains(&value) { return Err("roulette start must be an integer from 1 to 12".into()); }
                if self.quality.set_roulette_start(value as u32) { self.reset_samples(); }
            }
            Control::RouletteVariance => { if self.quality.set_roulette_variance(value) { self.reset_samples(); } }
            Control::Resample => self.reset_samples(),
            Control::Defaults => {
                let defaults = crate::panel::PanelValues::default();
                self.reflection_strength = defaults.reflection_strength;
                self.glass_roughness = defaults.reflection_roughness;
                self.background_blur = defaults.background_blur;
                self.glass_edge_width = defaults.glass_edge_width;
                self.glass_color = defaults.glass_color;
                self.glass_opacity = defaults.glass_opacity;
                self.sharpen = defaults.sharpen;
                self.bloom = defaults.bloom; self.denoise = defaults.denoise; self.exposure_ev = defaults.exposure;
                self.quality = TraceQuality::default();
                self.aa = AntiAliasing::default();
                self.buffers.fog.clock.reset();
                self.frame.background.invalidate();
                let ramps = crate::ramps::RampSet::default();
                if self.scene.set_ramps(ramps.scene) { self.geometry_dirty = true; self.background_geometry_dirty = true; self.materials_dirty = true; self.fog_dirty = true; }
                self.glow_ramp = ramps.glow;
                self.queue.write_buffer(&self.glow_profile, 0, bytemuck::cast_slice(&crate::glow_ramp::samples(&self.glow_ramp)));
                let previous = self.scene.parameters;
                if self.scene.set_parameters(SceneParameters::default()) {
                    let mut lighting = self.scene.parameters;
                    lighting.motion_speed = previous.motion_speed;
                    if lighting != previous { self.geometry_dirty = true; self.background_geometry_dirty = true; self.materials_dirty = true; self.fog_dirty = true; }
                }
                if !self.glass { self.toggle_glass()?; }
                self.geometry_dirty |= self.scene.set_glass_edge_width(self.glass_edge_width);
                if let Some(surface) = self.glass_surface { self.geometry_dirty |= self.scene.set_glass_surface(surface, self.glass_edge_width)?; }
                self.materials_dirty |= self.scene.set_glass_reflectance(self.reflection_strength);
                self.materials_dirty |= self.scene.set_glass_roughness(self.glass_roughness);
                self.reset_samples();
            }
        }
        Ok(())
    }
    pub fn set_scene_time(&mut self, seconds: f64) {
        if !seconds.is_finite() || seconds < self.source_seconds { return; }
        if self.image_background.is_some() { self.source_seconds = seconds; return; }
        let next = phase_step(self.scene_seconds, seconds-self.source_seconds, self.scene.parameters.motion_speed);
        self.source_seconds = seconds;
        if !self.is_dragging() && next != self.scene_seconds {
            self.scene_seconds = next;
            self.scene_dirty = true;
        }
    }
    pub fn begin_drag(&mut self, uv: [f32; 2], grab_radius: f32) -> bool {
        let aspect = self.frame.size.0 as f32/self.frame.size.1 as f32;
        let began = !self.frame.background.is_dirty() && world_from_uv(uv, aspect)
            .is_some_and(|point| self.interaction.begin(&self.scene, point, grab_radius));
        if began {
            // Freeze the pose used by picking: pending active time belongs to
            // an unsubmitted frame. Carry its bias through release/resume.
            self.scene_seconds = self.submitted_scene_seconds;
            self.scene_dirty = true;
        }
        began
    }
    pub fn drag_to(&mut self, uv: [f32; 2]) -> bool {
        let aspect = self.frame.size.0 as f32/self.frame.size.1 as f32;
        let changed = world_from_uv(uv, aspect).is_some_and(|point| self.interaction.move_to(point));
        self.scene_dirty |= changed;
        if changed { self.reset_samples(); }
        changed
    }
    pub fn end_drag(&mut self, commit: bool) -> bool {
        let ended = self.interaction.finish(commit);
        self.scene_dirty |= ended;
        if ended && !commit { self.reset_samples(); }
        ended
    }
    pub fn is_dragging(&self) -> bool { self.interaction.is_dragging() }
    pub fn motion_running(&self) -> bool { self.image_background.is_none() && self.scene.parameters.motion_speed > 0.0 }
    /// One explicit local image per instance. The original procedural scene stays available on restart.
    pub fn set_image_background(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
        if self.image_background.is_some() { return Err("image background already configured".into()); }
        self.install_media_background(0, 0, width, height, rgba)
    }

    fn install_media_background(&mut self, source: u64, sequence: u64, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
        self.check_error()?;
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let created = crate::image_background::ImageBackground::new(&self.device, &self.queue, &self.uniform, width, height, rgba);
        let validation = pollster::block_on(scope.pop());
        let image = created?;
        if let Some(error) = validation { return Err(format!("image background validation: {error}")); }
        self.image_background = Some(image);
        self.media_revision = Some((source, sequence));
        self.frame.background.invalidate();
        self.reset_samples();
        eprintln!("[pion-raytrace] media source={source} frame={sequence} {width}x{height}; finite cover plane");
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
        if let Some(error) = validation { return Err(format!("media frame validation: {error}")); }
        self.media_revision = Some((source, sequence));
        self.frame.background.invalidate();
        self.reset_samples();
        Ok(true)
    }
    /// Apply layout-owned glass and emission without invalidating background geometry.
    pub fn set_ui_materials(&mut self, snapshot: crate::ui_material::UiMaterialSnapshot) -> Result<(), String> {
        self.check_error()?;
        snapshot.validate()?;
        if snapshot == self.ui_material_snapshot { return Ok(()); }
        let previous = self.ui_material_snapshot;
        let changed = self.scene.set_ui_glass(if self.glass { snapshot.glass } else { None }, self.glass_edge_width)?;
        if changed {
            self.geometry_dirty = true;
            self.reset_samples();
            if let Err(error) = self.scene.validate() {
                if let Err(rollback) = self.scene.set_ui_glass(if self.glass { previous.glass } else { None }, self.glass_edge_width) {
                    record_error(&self.errors, format!("UI material rollback: {rollback}"));
                }
                return Err(error);
            }
            let depth = self.scene.required_bvh_stack();
            if depth > self.pipelines.trace_stack_capacity {
                let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
                let trace = Pipelines::create_trace(&self.device, &self.pipelines.trace_layout, depth);
                let validation = pollster::block_on(scope.pop());
                if let Some(error) = validation {
                    if let Err(rollback) = self.scene.set_ui_glass(if self.glass { previous.glass } else { None }, self.glass_edge_width) {
                        record_error(&self.errors, format!("UI material rollback: {rollback}"));
                    }
                    return Err(format!("UI material trace validation: {error}"));
                }
                self.pipelines.trace = trace.0;
                self.pipelines.optical_guide = trace.1;
                self.pipelines.trace_stack_capacity = depth;
            }
        }
        if previous.emission != snapshot.emission {
            self.ui_dirty = true;
            self.reset_samples();
        }
        self.ui_material_snapshot = snapshot;
        Ok(())
    }

    pub fn set_glass_surface(&mut self, surface: crate::glass_surface::GlassSurface) -> Result<(), String> {
        surface.world_geometry().map_err(str::to_string)?;
        if self.glass_surface == Some(surface) { return Ok(()); }
        if self.glass && self.scene.set_glass_surface(surface, self.glass_edge_width)? {
            self.geometry_dirty = true;
            self.reset_samples();
        }
        self.glass_surface = Some(surface);
        Ok(())
    }
    pub fn toggle_glass(&mut self) -> Result<(), String> {
        self.end_drag(false);
        let mut scene = Scene::reference(!self.glass);
        scene.set_parameters(self.scene.parameters);
        scene.set_ramps(self.scene.ramps);
        scene.set_glass_edge_width(self.glass_edge_width);
        if !self.glass {
            if let Some(surface) = self.glass_surface { scene.set_glass_surface(surface, self.glass_edge_width)?; }
            scene.set_ui_glass(self.ui_material_snapshot.glass, self.glass_edge_width)?;
        }
        scene.set_pose(self.scene_seconds, self.interaction.offsets());
        scene.set_glass_reflectance(self.reflection_strength);
        scene.set_glass_roughness(self.glass_roughness);
        scene.validate()?;
        let scene_depth = scene.required_bvh_stack();
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let new_trace = (scene_depth > self.pipelines.trace_stack_capacity).then(|| {
            let capacity = scene_depth;
            (Pipelines::create_trace(&self.device, &self.pipelines.trace_layout, capacity), capacity)
        });
        let resources = SceneBuffers::new(&self.device, &self.queue, &scene).and_then(|buffers| {
            FrameResources::new(&self.device, &self.pipelines, &self.uniform, &self.hybrid_uniform, &self.ui_material_buffer, &buffers, &self.glow_profile, &scene, self.frame.size).map(|frame| (buffers, frame))
        });
        let validation = pollster::block_on(scope.pop());
        let (buffers, frame) = resources?;
        if let Some(error) = validation { return Err(format!("scene validation: {error}")); }
        if let Some((trace, capacity)) = new_trace {
            self.pipelines.trace = trace.0;
            self.pipelines.optical_guide = trace.1;
            self.pipelines.trace_stack_capacity = capacity;
        }
        if self.cpu_timings.is_some() { eprintln!("[pion-raytrace] trace stack capacity {}; scene BVH depth {scene_depth}", self.pipelines.trace_stack_capacity); }
        self.interaction.retire_missing_selection(&scene);
        self.glass = !self.glass; self.scene = scene; self.buffers = buffers; self.frame = frame;
        self.last_history = 1; self.scene_dirty = false; self.materials_dirty = false; self.geometry_dirty = false; self.background_geometry_dirty = false; self.fog_dirty = false;
        self.reset_samples();
        Ok(())
    }
    pub fn status(&self) -> String {
        let selected = self.interaction.selected().map(|id| self.scene.object_label(id)).unwrap_or_else(|| "none".into());
        let filter = if self.denoise { if self.was_moving { "temporal+optical residual" } else { "optical residual" } } else { "off" };
        let glass_paths = self.quality.glass_samples();
        let roulette = if self.quality.roulette_enabled() { format!("on from {}", self.quality.roulette_start()) } else { "off".into() };
        let glass_sampling = if !self.glass { "glass inactive".into() }
            else { format!("center-glass {} spp/frame, target {} spp", glass_paths, self.aa.glass_target(self.options.max_samples, glass_paths)) };
        let tint = self.glass_color.map(|channel| (channel.clamp(0.0, 1.0)*255.0).round() as u8);
        let sampling = if self.live_budget > 0 { format!("background raster | live {} glass paths/frame, {glass_sampling}, seq {} | denoise {filter}", self.live_budget, self.trace_sequence) }
            else { format!("background raster | glass step {} / {}, {glass_sampling} | denoise {filter}", self.samples, self.options.max_samples) };
        let params = self.scene.parameters;
        let extra = format!(" | AA {} step{} k{:.2} threshold{:.3} radius{:.1} | curve {:.2}/{:.2}/{:.2} particle {:.2}/{:.2}/{:.2} speed {:.2}",
            if self.aa.enabled { "on" } else { "off" }, self.aa.effective_samples(), self.aa.strength, self.aa.threshold, self.aa.radius,
            params.curve_brightness, params.curve_width, params.curve_saturation, params.particle_brightness, params.particle_size, params.particle_saturation, params.motion_speed);
        format!("{sampling} | {}x{} hybrid ({:.2}x) | glass {} F0 {:.2} rough {:.0}% blur {:.0}% rim {:.3} tint #{:02X}{:02X}{:02X} opacity {:.0}% | sharp {:.2} | bloom {} | RR {roulette} var {:.2} | EV {:+.2} | t {:.2} | {}{}", self.frame.size.0, self.frame.size.1, self.options.render_scale, if self.glass { "on" } else { "off" }, self.reflection_strength, self.glass_roughness*100.0, self.background_blur*100.0, self.glass_edge_width, tint[0], tint[1], tint[2], self.glass_opacity*100.0, self.sharpen, if self.bloom { "on" } else { "off" }, self.quality.roulette_variance(), self.exposure_ev, self.submitted_scene_seconds, if self.is_dragging() { "drag: " } else { "selected: " }, format!("{selected}{extra}"))
    }
    pub fn render(&mut self, moving: bool, panel: &crate::panel::PanelDraw, scale: f32, forced_colors: bool) -> Result<(), String> {
        let timing = (self.cpu_timings.is_some() && !forced_colors).then(crate::cpu_timings::FrameTiming::start);
        self.check_error()?;
        let surface = self.surface.as_ref().ok_or("standalone render requires a surface")?;
        // Acquisition has submitted no new work. An explicitly stale/lost
        // swapchain can be reconfigured once without replaying a sample.
        let mut attempt = 0;
        let target = loop {
            match surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(frame) | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => break frame,
                status if may_reconfigure(&status, attempt) => {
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
        self.render_target(moving, panel, scale, forced_colors, &texture, &view, Some(Box::new(move || queue.present(target))), timing)
    }
    /// Device identity is shared by cloned wgpu handles.
    pub fn uses_device(&self, device: &wgpu::Device) -> bool { self.device == *device }
    /// Draw the panel over a caller-owned, already rendered target.
    pub fn render_overlay(&mut self, view: &wgpu::TextureView, panel: &crate::panel::PanelDraw, scale: f32) -> Result<(), String> {
        if panel.commands.is_empty() { return Ok(()); }
        self.check_error()?;
        if self.config.width == 0 || self.config.height == 0 || !scale.is_finite() || !(0.5..=8.0).contains(&scale) {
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
        self.device.poll(wgpu::PollType::Poll).map_err(|e| format!("GPU poll: {e}"))?;
        if let Some(error) = validation { return Err(format!("panel validation: {error}")); }
        self.check_error()?;
        prepared
    }
    /// Acquisition and presentation belong to the caller; CPU present statistics are omitted.
    pub fn render_into(&mut self, moving: bool, panel: &crate::panel::PanelDraw, scale: f32, forced_colors: bool, target: &wgpu::Texture, view: &wgpu::TextureView) -> Result<(), String> {
        self.render_target(moving, panel, scale, forced_colors, target, view, None, None)
    }
    fn render_target(&mut self, moving: bool, panel: &crate::panel::PanelDraw, scale: f32, forced_colors: bool, target: &wgpu::Texture, view: &wgpu::TextureView, mut present: Option<Box<dyn FnOnce()>>, mut timing: Option<crate::cpu_timings::FrameTiming>) -> Result<(), String> {
        // Shared targets have no presentation boundary; omit CPU present statistics.
        if let Some(timing) = &mut timing { timing.mark(0); }
        self.check_error()?;
        if forced_colors && self.capture_pending.is_some() { return Err("capture disabled in forced colors".into()); }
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
            self.queue.submit(Some(encoder.finish()));
            if let Some(present) = present.take() { present(); }
            if let Some(error) = pollster::block_on(scope.pop()) { return Err(format!("frame validation: {error}")); }
            self.device.poll(wgpu::PollType::Poll).map_err(|e| format!("GPU poll: {e}"))?;
            return self.check_error();
        }
        let now = Instant::now();
        let mut changed = false;
        let mut motion_pixels = 0.0;
        if self.scene_dirty || self.geometry_dirty {
            let pose_changed = self.scene.set_pose(self.scene_seconds, self.interaction.offsets());
            self.fog_dirty |= pose_changed && self.scene.last_pose_affects_fog();
            self.background_geometry_dirty |= pose_changed && self.scene.last_pose_affects_background();
            // A rim edit may already have updated both current and rest
            // geometry; it still requires upload when the XY pose is unchanged.
            changed = pose_changed || self.geometry_dirty;
            if changed {
                self.buffers.upload(&self.queue, &self.scene);
                motion_pixels = self.scene.last_pose_displacement()*self.frame.size.1 as f32;
            }
            self.scene_dirty = false;
            self.geometry_dirty = false;
        }
        if self.materials_dirty {
            self.queue.write_buffer(&self.buffers.materials, 0, bytemuck::cast_slice(&self.scene.materials));
            self.materials_dirty = false;
            self.reset_samples();
            changed = true;
        }
        // CPU illumination changes independently of GPU density transport.
        let image_background = self.image_background.is_some();
        let lighting_changed = self.fog_dirty && !image_background;
        if lighting_changed {
            self.buffers.fog.upload(&self.queue, &self.scene);
            self.fog_dirty = false;
        }
        let flow_step = if image_background { None } else { self.buffers.fog.clock.plan(self.scene_seconds) };
        if let Some(step) = flow_step {
            self.buffers.fog.flow.prepare(&self.queue, step.dt, step.phase, step.reset);
        }
        let fog_changed = lighting_changed || flow_step.is_some();
        if self.background_geometry_dirty && !image_background {
            if let Err(error) = self.frame.background.refresh(&self.device, &self.queue, &self.scene) {
                let validation = pollster::block_on(scope.pop());
                return Err(validation.map_or(error.clone(), |gpu| format!("{error}; GPU validation: {gpu}")));
            }
            self.background_geometry_dirty = false;
        } else if fog_changed {
            self.frame.background.invalidate();
        }
        let elapsed = self.last_trace_time.map_or(0.0, |previous| now.duration_since(previous).as_secs_f64());
        let plan = history_plan(self.samples > 0, moving, self.was_moving, hybrid_history_changed(changed, fog_changed, moving),
            self.denoise, elapsed, motion_pixels);
        if plan.reset { self.reset_samples(); }
        let region = if self.glass { crate::hybrid_region::glass_region(&self.scene, self.frame.size) } else { None };
        let take_sample = region.is_some() && (moving || self.needs_samples());
        let background_dirty = self.frame.background.is_dirty();
        let seed = take_sample || background_dirty || self.ui_dirty || changed;
        let image_mode = u32::from(image_background);
        let region_uniform = region.map_or([u32::MAX, 0, 0, image_mode], |r| [r.primitive, r.origin.0, r.origin.1, image_mode]);
        self.queue.write_buffer(&self.hybrid_uniform, 0, bytemuck::cast_slice(&region_uniform));
        let button_index = self.scene.primitives.iter().position(|p| p.data[0] == crate::gpu_types::ELLIPSE_GLASS && p.data[3] == 3001).map_or(u32::MAX, |i| i as u32);
        let ui = crate::ui_material::GpuUiMaterial::from_snapshot(self.ui_material_snapshot, button_index);
        self.queue.write_buffer(&self.ui_material_buffer, 0, bytemuck::bytes_of(&ui));
        let budget = self.aa.frame_budget(if moving { 0 } else { self.samples }, self.options.max_samples);
        let aa = self.aa.uniform();
        // Ping-pong follows submissions, independent of paths per submission.
        let output = history_target(self.last_history, take_sample);
        let mut background = self.scene.background;
        background[3] = budget as f32;
        let uniforms = GpuUniforms {
            viewport: [self.frame.size.0, self.frame.size.1, self.samples, self.options.max_bounces],
            look: [self.exposure_ev.exp2(), if self.bloom { 0.65 } else { 0.0 }, 0.65, 14.0*self.options.render_scale],
            background,
            // Bit 0: encode for a non-sRGB attachment; bit 1: display-referred SDR media.
            counts: [self.scene.primitives.len() as u32, self.scene.nodes.len() as u32, self.scene.lights.len() as u32, u32::from(!self.config.format.is_srgb()) | (image_mode << 1)],
            temporal: [self.trace_sequence, plan.mode, DYNAMIC_HISTORY_PATHS, u32::from(self.denoise)],
            reuse: [plan.retention, 0.002, 0.95, self.quality.roulette_variance()],
            quality: [if self.glass { self.quality.glass_samples() as f32 } else { 0.0 }, self.quality.active_roulette_start() as f32, self.sharpen, aa[0]],
            glass: [pion_ui::color::srgb_to_linear(self.glass_color[0]), pion_ui::color::srgb_to_linear(self.glass_color[1]), pion_ui::color::srgb_to_linear(self.glass_color[2]), self.glass_opacity],
            post: [32.0*self.background_blur*self.background_blur*self.options.render_scale, aa[1], aa[2], aa[3]],
            fog_min: [self.buffers.fog.volume.min[0], self.buffers.fog.volume.min[1], self.buffers.fog.volume.min[2], 80.0],
            fog_size: [self.buffers.fog.volume.size[0], self.buffers.fog.volume.size[1], self.buffers.fog.volume.size[2], 0.9],
        };
        self.queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniforms));
        if let Some(timing) = &mut timing { timing.mark(1); }
        use crate::gpu_timings::{FrameInfo, Stage};
        let mut gpu_frame = if self.capture_pending.is_none() {
            self.gpu_timings.as_mut().and_then(|timings| timings.begin(FrameInfo {
                viewport: self.frame.size, sequence: submitted_sequence(self.trace_sequence, take_sample),
                base_budget: 0,
                glass_budget: if take_sample { self.quality.glass_samples() } else { 0 },
                moving, sampled: take_sample,
            }))
        } else { None };
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("raytrace-frame") });
        // Both the camera prefix and secondary rays read the fixed composed field.
        if flow_step.is_some() {
            self.buffers.fog.flow.encode_advect(&mut encoder, gpu_frame.as_mut().map(|frame| frame.compute_writes(Stage::FogAdvect)));
        }
        if fog_changed {
            self.buffers.fog.flow.encode_compose(&mut encoder, flow_step.is_some(), gpu_frame.as_mut().map(|frame| frame.compute_writes(Stage::FogCompose)));
        }
        // The raster shares residual scratch. Optical guides also need a fresh
        // raster on post-only redraws, even when no new path batch is taken.
        if seed || self.denoise {
            // Clone the query handle so both timestamp descriptors can coexist.
            let fog_query = if background_dirty && !image_background { gpu_frame.as_mut().map(|frame| {
                let writes = frame.compute_writes(Stage::FogPrefix);
                (writes.query_set.clone(), writes.beginning_of_pass_write_index, writes.end_of_pass_write_index)
            }) } else { None };
            let fog_writes = fog_query.as_ref().map(|(query_set, start, end)| wgpu::ComputePassTimestampWrites { query_set, beginning_of_pass_write_index: *start, end_of_pass_write_index: *end });
            let raster_writes = gpu_frame.as_mut().map(|frame| frame.render_writes(Stage::BackgroundRaster));
            if let Some(image) = &self.image_background {
                image.encode(&mut encoder, self.frame.background.view(), raster_writes);
                self.frame.background.mark_clean();
            } else {
                self.frame.background.encode(&mut encoder, fog_writes, raster_writes);
            }
        }
        if seed {
            compute(&mut encoder, &self.pipelines.seed, &self.frame.trace[output], self.frame.size, gpu_frame.as_mut().map(|frame| frame.compute_writes(Stage::BackgroundSeed)));
        }
        if let Some(region) = region.filter(|_| take_sample) {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("glass-path-lanes"), timestamp_writes: gpu_frame.as_mut().map(|frame| frame.compute_writes(Stage::Trace)) });
            pass.set_pipeline(&self.pipelines.trace);
            pass.set_bind_group(0, &self.frame.trace[output], &[]);
            // Each workgroup owns one pixel and distributes its N paths over the shader's fixed lane group.
            pass.dispatch_workgroups(region.size.0, region.size.1, 1);
        }
        if self.glass && self.background_blur > 0.0 {
            compute(&mut encoder, &self.pipelines.background_downsample, &self.frame.background_downsample[output], self.frame.half, gpu_frame.as_mut().map(|frame| frame.compute_writes(Stage::BackgroundDownsample)));
            compute(&mut encoder, &self.pipelines.background_h, &self.frame.background_h, self.frame.half, gpu_frame.as_mut().map(|frame| frame.compute_writes(Stage::BackgroundHorizontal)));
            compute(&mut encoder, &self.pipelines.background_v, &self.frame.background_v, self.frame.half, gpu_frame.as_mut().map(|frame| frame.compute_writes(Stage::BackgroundVertical)));
        }
        compute(&mut encoder, &self.pipelines.composite, &self.frame.composite[output], self.frame.size, gpu_frame.as_mut().map(|frame| frame.compute_writes(Stage::Composite)));
        if self.denoise {
            // Guide and first filter share one measured stage; dispatches have separate usage scopes.
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("optical-guide-and-residual"),
                    timestamp_writes: gpu_frame.as_mut().map(|frame| frame.compute_writes(Stage::DenoiseSmall)),
                });
                pass.set_pipeline(&self.pipelines.optical_guide);
                pass.set_bind_group(0, &self.frame.trace[output], &[]);
                pass.dispatch_workgroups(self.frame.size.0.div_ceil(8),self.frame.size.1.div_ceil(8),1);
                pass.set_pipeline(&self.pipelines.filter_small);
                pass.set_bind_group(0, &self.frame.denoise_first[output], &[]);
                pass.dispatch_workgroups(self.frame.size.0.div_ceil(8),self.frame.size.1.div_ceil(8),1);
            }
            compute(&mut encoder, &self.pipelines.filter_wide, &self.frame.denoise_second[output], self.frame.size, gpu_frame.as_mut().map(|frame| frame.compute_writes(Stage::DenoiseWide)));
        }
        // Filter display copies only: HDR history keeps its original temporal/statistical meaning.
        if self.bloom {
            compute(&mut encoder, &self.pipelines.extract, &self.frame.extract, self.frame.half, gpu_frame.as_mut().map(|frame| frame.compute_writes(Stage::BloomExtract)));
            compute(&mut encoder, &self.pipelines.horizontal, &self.frame.horizontal, self.frame.half, gpu_frame.as_mut().map(|frame| frame.compute_writes(Stage::BloomHorizontal)));
            compute(&mut encoder, &self.pipelines.vertical, &self.frame.vertical, self.frame.half, gpu_frame.as_mut().map(|frame| frame.compute_writes(Stage::BloomVertical)));
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("raytrace-resolve"),
                timestamp_writes: gpu_frame.as_mut().map(|frame| frame.render_writes(Stage::Resolve)),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipelines.resolve);
            pass.set_bind_group(0, &self.frame.resolve[output], &[]);
            pass.draw(0..3, 0..1);
            if !panel.commands.is_empty() { if let Some(gpu) = &self.panel_gpu { gpu.paint(&mut pass); } }
        }
        let capture_now = self.capture_pending.as_ref().is_some_and(|request| {
            !moving && (region.is_none() || self.samples.saturating_add(if take_sample { budget } else { 0 }) >= self.options.max_samples)
                && request.expected_size.is_none_or(|size| size == (self.config.width, self.config.height))
        });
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
        self.queue.submit(Some(commands));
        // Retain submitted query/readback resources even if later validation fails.
        let gpu_submission = gpu_frame.and_then(|frame| self.gpu_timings.as_mut().map(|timings| timings.submitted(frame)));
        let capture_rx = if capture_now {
            let (tx, rx) = std::sync::mpsc::channel();
            self.capture_buffer.as_ref().expect("capture buffer retained").slice(..).map_async(wgpu::MapMode::Read, move |result| { let _ = tx.send(result); });
            Some(rx)
        } else { None };
        if take_sample {
            self.trace_sequence = submitted_sequence(self.trace_sequence, take_sample);
            self.last_trace_time = Some(now);
        }
        if let Some(timing) = &mut timing { timing.mark(3); }
        if let Some(present) = present.take() { present(); }
        if let Some(timing) = &mut timing { timing.mark(4); }
        let validation = pollster::block_on(scope.pop());
        if let Some(rx) = capture_rx {
            if let Err(error) = self.device.poll(wgpu::PollType::wait_indefinitely()) {
                let error = format!("capture GPU completion unknown: {error}");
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
            let samples = self.samples.saturating_add(if take_sample { budget } else { 0 });
            crate::capture::write_ppm(&request.path, self.config.width, self.config.height, &pixels, self.config.format, self.trace_sequence, samples)?;
            eprintln!("[pion-raytrace] capture path={} size={}x{} format={:?} sequence={} samples={}", request.path.display(), self.config.width, self.config.height, self.config.format, self.trace_sequence, samples);
        } else {
            if let Some(error) = validation { return Err(format!("frame validation: {error}")); }
            self.check_error()?;
            self.device.poll(wgpu::PollType::Poll).map_err(|e| format!("GPU poll: {e}"))?;
            self.check_error()?;
            if let Some(submission) = gpu_submission { submission.accept(); }
            if let Some(timing) = &mut timing { timing.mark(5); }
            if let Some(timings) = &mut self.gpu_timings { timings.poll(); }
        }
        self.ui_dirty = false;
        // Adopt transport state only after this submission's validation/poll checks.
        if let Some(step) = flow_step {
            self.buffers.fog.flow.commit();
            self.buffers.fog.clock.commit(step);
        }
        if take_sample {
            // Counter measures AA accumulation steps; glass paths are tracked separately.
            self.samples = self.samples.saturating_add(budget); self.last_history = output;
        }
        if seed { self.submitted_scene_seconds = self.scene_seconds; }
        self.was_moving = moving;
        let sampling_settled = take_sample && !moving && !self.needs_samples();
        self.live_budget = if moving && take_sample { self.quality.glass_samples() } else { 0 };
        if !moving && !self.needs_samples() {
            if let Some(timings) = &mut self.gpu_timings { timings.flush_idle(); }
        }
        if !capture_now {
            if let (Some(stats), Some(timing)) = (&mut self.cpu_timings, timing) {
                stats.record(timing, take_sample, moving, (self.config.width, self.config.height), if take_sample { self.quality.glass_samples() } else { 0 });
                if sampling_settled { stats.flush_idle(); }
            }
        }
        Ok(())
    }
    /// Ok means this device's submitted work completed; a retained GPU error is
    /// reported separately. Err means completion is unknown and the owner must
    /// retain this device, surface and native handles.
    pub fn finish(&self) -> Result<Option<String>, String> {
        if let Some(error) = &self.capture_unknown { return Err(error.clone()); }
        self.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| format!("GPU completion unknown: {e}"))?;
        Ok(self.check_error().err())
    }
    fn check_error(&self) -> Result<(), String> {
        let error = self.errors.lock().map_err(|_| "GPU error state poisoned")?;
        match &*error { Some(error) => Err(error.clone()), None => Ok(()) }
    }
}
#[cfg(test)]
fn adjusted_material_value(current: f32, delta: f32, min: f32, max: f32) -> Option<f32> {
    (current.is_finite() && delta.is_finite()).then(|| (current+delta).clamp(min, max))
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
fn hybrid_history_changed(geometry: bool, fog: bool, moving: bool) -> bool { (geometry || fog) && !moving }
fn needs_trace(moving: bool, was_moving: bool, samples: u32, max: u32) -> bool {
    moving || moving != was_moving || samples < max
}
fn submitted_sequence(sequence: u32, traced: bool) -> u32 {
    sequence.wrapping_add(u32::from(traced))
}
fn history_target(last: usize, take_sample: bool) -> usize {
    if take_sample { 1-last } else { last }
}
fn may_reconfigure(status: &wgpu::CurrentSurfaceTexture, attempt: u32) -> bool {
    attempt == 0 && matches!(status, wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost)
}
fn record_error(errors: &Mutex<Option<String>>, message: String) {
    if let Ok(mut error) = errors.lock() { if error.is_none() { *error = Some(message.chars().take(1024).collect()); } }
}
fn frame_size(width: u32, height: u32, options: &RenderOptions, limits: &wgpu::Limits) -> Result<(u32, u32), String> {
    let max = limits.max_texture_dimension_2d;
    if width == 0 || height == 0 || width > max || height > max { return Err("frame dimensions exceed GPU limits".into()); }
    let size = (((width as f64*options.render_scale as f64).round() as u32).max(1), ((height as f64*options.render_scale as f64).round() as u32).max(1));
    // Two base histories, two reflection histories and two guides (RGBA32F), plus three full and three half RGBA16F display images.
    // Background raster shares denoise scratch. Prefix, vertices and other fixed resources remain additional.
    // Rejected dimensions are never silently downscaled.
    let bytes = size.0 as u64*size.1 as u64*120 + size.0.div_ceil(2) as u64*size.1.div_ceil(2) as u64*24;
    if bytes > 1024*1024*1024 { return Err("HDR frame images exceed the prototype's 1 GiB image budget; fixed and vertex resources are additional; choose an explicit render scale".into()); }
    Ok(size)
}
fn storage<T: Pod + Zeroable>(device: &wgpu::Device, label: &str, data: &[T]) -> Result<wgpu::Buffer, String> {
    let bytes = if data.is_empty() { bytemuck::bytes_of(&T::zeroed()).to_vec() } else { bytemuck::cast_slice(data).to_vec() };
    if bytes.len() as u64 > device.limits().max_storage_buffer_binding_size as u64 { return Err(format!("{label} exceeds storage binding limit")); }
    Ok(device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: &bytes, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST }))
}
impl GpuFog {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene) -> Self {
        let volume = crate::volume::FogVolume::build(&scene.primitives, &scene.materials, &scene.fog);
        let [width, height, depth] = volume.dimensions;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fog-volume"), size: wgpu::Extent3d { width, height, depth_or_array_layers: depth },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[],
        });
        let source_view = texture.create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("fog-linear"), address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge, address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let flow = crate::fog_flow::FogFlow::new(device, &source_view, &sampler, volume.dimensions, volume.min, volume.size);
        // Keep a stable output binding while the private density pair alternates.
        let view = flow.view().clone();
        let fog = Self { texture, view, sampler, volume, density: scene.fog.clone(), flow, clock: Default::default() };
        fog.write(queue);
        fog
    }
    fn write(&self, queue: &wgpu::Queue) {
        let volume = &self.volume;
        let [width, height, depth] = volume.dimensions;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &self.texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &volume.half_bytes(),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 8), rows_per_image: Some(height) },
            wgpu::Extent3d { width, height, depth_or_array_layers: depth },
        );
    }
    fn upload(&mut self, queue: &wgpu::Queue, scene: &Scene) {
        if self.density != scene.fog {
            self.volume.update_density(&scene.fog);
            self.density.clone_from(&scene.fog);
            self.clock.reset();
        }
        self.volume.update_lighting(&scene.primitives, &scene.materials);
        self.write(queue);
    }
}
impl SceneBuffers {
    fn upload(&self, queue: &wgpu::Queue, scene: &Scene) {
        queue.write_buffer(&self.primitives, 0, bytemuck::cast_slice(&scene.primitives));
        queue.write_buffer(&self.nodes, 0, bytemuck::cast_slice(&scene.nodes));
        if !scene.lights.is_empty() { queue.write_buffer(&self.lights, 0, bytemuck::cast_slice(&scene.lights)); }
    }
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene) -> Result<Self, String> {
        let mut primitives = scene.primitives.clone();
        primitives.push(GpuPrimitive::zeroed());
        let mut nodes = scene.nodes.clone();
        nodes.resize(nodes.len() + 2, GpuBvhNode::zeroed());
        Ok(Self { fog: GpuFog::new(device, queue, scene), primitives: storage(device, "primitives", &primitives)?, nodes: storage(device, "BVH", &nodes)?, materials: storage(device, "materials", &scene.materials)?, lights: {
            // Reserve all actual particle candidates, including currently dark ones.
            let capacity = scene.primitives.iter().filter(|p| crate::scene::is_particle_object(p.data[3])).count().max(1);
            let mut lights = scene.lights.clone(); lights.resize(capacity, GpuLight::zeroed());
            storage(device, "lights", &lights)?
        } })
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
impl Pipelines {
    fn create_trace(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, capacity: u32) -> (wgpu::ComputePipeline, wgpu::ComputePipeline) {
        let source = crate::trace_specialization::trace_source(capacity);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("trace"), source: wgpu::ShaderSource::Wgsl(source.into()) });
        (compute_pipeline(device, layout, &module, "main"), compute_pipeline(device, layout, &module, "build_optical_guide"))
    }
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat, trace_stack_capacity: u32) -> Self {
        let compute_stage = wgpu::ShaderStages::COMPUTE;
        let fragment_stage = wgpu::ShaderStages::FRAGMENT;
        let mut entries = vec![uniform_entry(compute_stage)];
        for binding in 1..=4 { entries.push(entry(binding, compute_stage, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None })); }
        entries.push(texture_entry(5, compute_stage)); entries.push(image_entry(6, wgpu::TextureFormat::Rgba32Float));
        entries.push(image_entry(7, wgpu::TextureFormat::Rgba32Float)); entries.push(texture_entry(8, compute_stage));
        entries.push(texture_entry(9, compute_stage)); entries.push(image_entry(10, wgpu::TextureFormat::Rgba32Float));
        entries.push(entry(11, compute_stage, wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D3, multisampled: false }));
        entries.push(entry(12, compute_stage, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)));
        entries.push(texture_entry(13, compute_stage));
        entries.push(entry(14, compute_stage, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: std::num::NonZeroU64::new(16) }));
        entries.push(entry(15, compute_stage, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: std::num::NonZeroU64::new(64) }));
        entries.push(image_entry(16, wgpu::TextureFormat::Rgba16Float));
        let trace_layout = layout(device, entries);
        let (trace, optical_guide) = Self::create_trace(device, &trace_layout, trace_stack_capacity);
        let seed_source = crate::trace_specialization::trace_source(64);
        let seed_module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("background-seed"), source: wgpu::ShaderSource::Wgsl(seed_source.into()) });
        let seed = compute_pipeline(device, &trace_layout, &seed_module, "seed_background");
        let bloom_layout = layout(device, vec![uniform_entry(compute_stage), texture_entry(1, compute_stage), image_entry(2, wgpu::TextureFormat::Rgba16Float)]);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("bloom"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/bloom.wgsl").into()) });
        let glow_layout = layout(device, vec![uniform_entry(compute_stage), texture_entry(1, compute_stage), image_entry(2, wgpu::TextureFormat::Rgba16Float),
            entry(3, compute_stage, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: std::num::NonZeroU64::new((crate::glow_ramp::GLOW_RAMP_SAMPLES*4) as u64) })]);
        let extract = compute_pipeline(device, &glow_layout, &module, "extract");
        let horizontal = compute_pipeline(device, &glow_layout, &module, "blur_h");
        let vertical = compute_pipeline(device, &glow_layout, &module, "blur_v");
        let glass_module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("glass"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/glass.wgsl").into()) });
        let background_downsample = compute_pipeline(device, &bloom_layout, &glass_module, "background_downsample");
        let background_h = compute_pipeline(device, &bloom_layout, &glass_module, "background_blur_h");
        let background_v = compute_pipeline(device, &bloom_layout, &glass_module, "background_blur_v");
        let glass_layout = layout(device, vec![uniform_entry(compute_stage), texture_entry(1, compute_stage), image_entry(2, wgpu::TextureFormat::Rgba16Float), texture_entry(3, compute_stage), texture_entry(4, compute_stage), texture_entry(5, compute_stage)]);
        let composite = compute_pipeline(device, &glass_layout, &glass_module, "composite");
        let resolve_layout = layout(device, vec![uniform_entry(fragment_stage), texture_entry(1, fragment_stage), texture_entry(2, fragment_stage), texture_entry(3, fragment_stage), texture_entry(4, fragment_stage)]);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("resolve"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/resolve.wgsl").into()) });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("resolve"), bind_group_layouts: &[Some(&resolve_layout)], immediate_size: 0 });
        let resolve = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("resolve"), layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs_main"), compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })] }),
            primitive: Default::default(), depth_stencil: None, multisample: Default::default(), multiview_mask: None, cache: None,
        });
        let denoise_layout = layout(device, vec![uniform_entry(compute_stage), texture_entry(1, compute_stage),
            texture_entry(2, compute_stage), image_entry(3, wgpu::TextureFormat::Rgba16Float),
            texture_entry(4, compute_stage), texture_entry(5, compute_stage)]);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("denoise"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/denoise.wgsl").into()) });
        let filter_small = compute_pipeline(device, &denoise_layout, &module, "filter_small");
        let filter_wide = compute_pipeline(device, &denoise_layout, &module, "filter_wide");
        Self { trace, seed, optical_guide, trace_stack_capacity, trace_layout, bloom_layout, glow_layout, extract, horizontal, vertical, resolve, resolve_layout,
            glass_layout, background_downsample, background_h, background_v, composite, denoise_layout, filter_small, filter_wide }
    }
}
fn image(device: &wgpu::Device, size: (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor { label: Some("raytrace-offscreen"), size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING | if format == wgpu::TextureFormat::Rgba16Float { wgpu::TextureUsages::RENDER_ATTACHMENT } else { wgpu::TextureUsages::COPY_SRC }, view_formats: &[] })
}
fn bind(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, resources: Vec<wgpu::BindingResource<'_>>) -> wgpu::BindGroup {
    let entries: Vec<_> = resources.into_iter().enumerate().map(|(binding, resource)| wgpu::BindGroupEntry { binding: binding as u32, resource }).collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("raytrace-resources"), layout, entries: &entries })
}
impl FrameResources {
    fn new(device: &wgpu::Device, pipelines: &Pipelines, uniform: &wgpu::Buffer, hybrid_uniform: &wgpu::Buffer, ui_material_buffer: &wgpu::Buffer, buffers: &SceneBuffers, glow_profile: &wgpu::Buffer, scene: &Scene, size: (u32, u32)) -> Result<Self, String> {
        let half = (size.0.div_ceil(2), size.1.div_ceil(2));
        let history = std::array::from_fn(|_| image(device, size, wgpu::TextureFormat::Rgba32Float));
        let guides = std::array::from_fn(|_| image(device, size, wgpu::TextureFormat::Rgba32Float));
        let reflection = std::array::from_fn(|_| image(device, size, wgpu::TextureFormat::Rgba32Float));
        let composite_image = image(device, size, wgpu::TextureFormat::Rgba16Float);
        let filtered = std::array::from_fn(|_| image(device, size, wgpu::TextureFormat::Rgba16Float));
        let bloom = std::array::from_fn(|_| image(device, half, wgpu::TextureFormat::Rgba16Float));
        let h: [wgpu::TextureView; 2] = std::array::from_fn(|i| history[i].create_view(&Default::default()));
        let g: [wgpu::TextureView; 2] = std::array::from_fn(|i| guides[i].create_view(&Default::default()));
        let r: [wgpu::TextureView; 2] = std::array::from_fn(|i| reflection[i].create_view(&Default::default()));
        let c = composite_image.create_view(&Default::default());
        let f: [wgpu::TextureView; 2] = std::array::from_fn(|i| filtered[i].create_view(&Default::default()));
        let b: [wgpu::TextureView; 3] = std::array::from_fn(|i| bloom[i].create_view(&Default::default()));
        let background = crate::background::Background::new(device, uniform, &buffers.fog.view, &buffers.fog.sampler, scene, size, &f[0])?;
        let trace = Self::trace_groups(device, pipelines, uniform, hybrid_uniform, ui_material_buffer, buffers, &background, &history, &guides, &reflection, &f[1]);
        let denoise_first = std::array::from_fn(|i| bind(device, &pipelines.denoise_layout, vec![uniform.as_entire_binding(),
            wgpu::BindingResource::TextureView(&c), wgpu::BindingResource::TextureView(&g[i]),
            wgpu::BindingResource::TextureView(&f[0]), wgpu::BindingResource::TextureView(&f[1]), wgpu::BindingResource::TextureView(&h[i])]));
        let denoise_second = std::array::from_fn(|i| bind(device, &pipelines.denoise_layout, vec![uniform.as_entire_binding(),
            wgpu::BindingResource::TextureView(&f[0]), wgpu::BindingResource::TextureView(&g[i]),
            wgpu::BindingResource::TextureView(&c), wgpu::BindingResource::TextureView(&f[1]), wgpu::BindingResource::TextureView(&h[i])]));
        let background_downsample = std::array::from_fn(|i| bind(device, &pipelines.bloom_layout, vec![uniform.as_entire_binding(), wgpu::BindingResource::TextureView(&h[i]), wgpu::BindingResource::TextureView(&b[0])]));
        let background_h = bind(device, &pipelines.bloom_layout, vec![uniform.as_entire_binding(), wgpu::BindingResource::TextureView(&b[0]), wgpu::BindingResource::TextureView(&b[1])]);
        let background_v = bind(device, &pipelines.bloom_layout, vec![uniform.as_entire_binding(), wgpu::BindingResource::TextureView(&b[1]), wgpu::BindingResource::TextureView(&b[0])]);
        let composite = std::array::from_fn(|i| bind(device, &pipelines.glass_layout, vec![uniform.as_entire_binding(), wgpu::BindingResource::TextureView(&h[i]), wgpu::BindingResource::TextureView(&c), wgpu::BindingResource::TextureView(&r[i]), wgpu::BindingResource::TextureView(&g[i]), wgpu::BindingResource::TextureView(&b[0])]));
        let extract = bind(device, &pipelines.glow_layout, vec![uniform.as_entire_binding(), wgpu::BindingResource::TextureView(&c), wgpu::BindingResource::TextureView(&b[0]), glow_profile.as_entire_binding()]);
        let horizontal = bind(device, &pipelines.glow_layout, vec![uniform.as_entire_binding(),
            wgpu::BindingResource::TextureView(&b[0]), wgpu::BindingResource::TextureView(&b[1]), glow_profile.as_entire_binding()]);
        let vertical = bind(device, &pipelines.glow_layout, vec![uniform.as_entire_binding(),
            wgpu::BindingResource::TextureView(&b[1]), wgpu::BindingResource::TextureView(&b[2]), glow_profile.as_entire_binding()]);
        let resolve = std::array::from_fn(|i| bind(device, &pipelines.resolve_layout, vec![uniform.as_entire_binding(),
            wgpu::BindingResource::TextureView(&c), wgpu::BindingResource::TextureView(&b[2]), wgpu::BindingResource::TextureView(&g[i]), wgpu::BindingResource::TextureView(&r[i])]));
        Ok(Self { background, _history: history, _guides: guides, _reflection: reflection, _composite: composite_image, _filtered: filtered, _bloom: bloom,
            trace, background_downsample, background_h, background_v, composite, denoise_first, denoise_second, extract, horizontal, vertical, resolve, size, half })
    }

    fn trace_groups(device: &wgpu::Device, pipelines: &Pipelines, uniform: &wgpu::Buffer, hybrid_uniform: &wgpu::Buffer, ui_material_buffer: &wgpu::Buffer, buffers: &SceneBuffers, background: &crate::background::Background, history: &[wgpu::Texture; 2], guides: &[wgpu::Texture; 2], reflection: &[wgpu::Texture; 2], optical_guide: &wgpu::TextureView) -> [wgpu::BindGroup; 2] {
        let h: [wgpu::TextureView; 2] = std::array::from_fn(|i| history[i].create_view(&Default::default()));
        let g: [wgpu::TextureView; 2] = std::array::from_fn(|i| guides[i].create_view(&Default::default()));
        let r: [wgpu::TextureView; 2] = std::array::from_fn(|i| reflection[i].create_view(&Default::default()));
        std::array::from_fn(|i| bind(device, &pipelines.trace_layout, vec![uniform.as_entire_binding(),
            buffers.primitives.as_entire_binding(), buffers.nodes.as_entire_binding(), buffers.materials.as_entire_binding(),
            buffers.lights.as_entire_binding(), wgpu::BindingResource::TextureView(&h[1-i]),
            wgpu::BindingResource::TextureView(&h[i]), wgpu::BindingResource::TextureView(&g[i]),
            wgpu::BindingResource::TextureView(&g[1-i]), wgpu::BindingResource::TextureView(&r[1-i]),
            wgpu::BindingResource::TextureView(&r[i]), wgpu::BindingResource::TextureView(&buffers.fog.view),
            wgpu::BindingResource::Sampler(&buffers.fog.sampler), wgpu::BindingResource::TextureView(background.view()), hybrid_uniform.as_entire_binding(), ui_material_buffer.as_entire_binding(), wgpu::BindingResource::TextureView(optical_guide)]))
    }
}
fn compute(encoder: &mut wgpu::CommandEncoder, pipeline: &wgpu::ComputePipeline, group: &wgpu::BindGroup, size: (u32, u32), timestamp_writes: Option<wgpu::ComputePassTimestampWrites<'_>>) {
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("raytrace-compute"), timestamp_writes });
    pass.set_pipeline(pipeline); pass.set_bind_group(0, group, &[]);
    pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
}

#[cfg(test)]
#[path = "denoise_gpu_tests.rs"]
mod denoise_gpu_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an explicitly authorized non-CPU Vulkan GPU"]
    fn real_gpu_media_plane_reflection_and_frame_replacement() {
        for format in [
            wgpu::TextureFormat::Rgba8UnormSrgb, wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Bgra8UnormSrgb, wgpu::TextureFormat::Bgra8Unorm,
        ] {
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
            label: Some("media reflection regression"), required_features: wgpu::Features::empty(),
            required_limits: limits, ..Default::default()
        })).expect("hardware Vulkan device unavailable");
        let errors = Arc::new(Mutex::new(Vec::new()));
        let report = errors.clone();
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| report.lock().unwrap().push(error.to_string())));
        let report = errors.clone();
        device.set_device_lost_callback(move |reason, message| {
            if reason != wgpu::DeviceLostReason::Destroyed { report.lock().unwrap().push(format!("device lost {reason:?}: {message}")); }
        });
        let mut renderer = pollster::block_on(Renderer::new_shared(&adapter, device, queue, 128, 64, format,
            RenderOptions { max_samples: 8, ..RenderOptions::default() }, false))
            .expect("renderer GPU requirements unavailable");
        let target = renderer.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("media reflection offscreen target"),
            size: wgpu::Extent3d { width: 128, height: 64, depth_or_array_layers: 1 },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        renderer.set_glass_surface(crate::glass_surface::GlassSurface {
            x: 8.0, y: 24.0, width: 48.0, height: 32.0,
            viewport_width: 128.0, viewport_height: 64.0, corner_radius: 16.0,
        }).unwrap();
        for (control, value) in [(crate::panel::Control::ReflectionStrength, 0.4),
            (crate::panel::Control::Bloom, 0.0), (crate::panel::Control::Sharpen, 0.0)] {
            renderer.apply_panel_edit(crate::panel::PanelEdit::scalar(control, value)).unwrap();
        }
        let mut split = Vec::new();
        for _ in 0..4 { for x in 0..8 {
            split.extend_from_slice(if x == 0 { &[255, 0, 0, 255] } else if x < 4 { &[0, 0, 0, 255] } else { &[0, 0, 255, 255] });
        }}
        assert!(renderer.update_media_background(1, 0, 8, 4, &split).unwrap());
        let read_pixel = |renderer: &mut Renderer, x: usize| -> [u8; 3] {
            renderer.render_into(false, &crate::panel::PanelDraw::default(), 1.0, false, &target, &view).expect("render target");
            if renderer.glass_visible() { assert_eq!(renderer.sample_count(), 8); }
            let scope = renderer.device.push_error_scope(wgpu::ErrorFilter::Validation);
            let buffer = renderer.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("media reflection readback"), size: 512 * 64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false,
            });
            let mut encoder = renderer.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { texture: &target, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(512), rows_per_image: Some(64) } },
                wgpu::Extent3d { width: 128, height: 64, depth_or_array_layers: 1 },
            );
            renderer.queue.submit([encoder.finish()]);
            let (tx, rx) = std::sync::mpsc::channel();
            buffer.map_async(wgpu::MapMode::Read, .., move |result| { let _ = tx.send(result); });
            renderer.device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU completion unknown");
            if let Some(error) = pollster::block_on(scope.pop()) { panic!("readback validation: {error}"); }
            rx.recv().expect("map callback lost").expect("GPU readback map failed");
            let mapped = buffer.get_mapped_range(..).expect("mapped range");
            let offset = 40 * 512 + x * 4;
            let pixel = match format {
                wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb =>
                    [mapped[offset + 2], mapped[offset + 1], mapped[offset]],
                wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb =>
                    [mapped[offset], mapped[offset + 1], mapped[offset + 2]],
                _ => unreachable!("unexpected readback format: {format:?}"),
            };
            drop(mapped);
            buffer.unmap();
            let recorded = errors.lock().unwrap();
            assert!(recorded.is_empty(), "GPU errors: {recorded:?}");
            pixel
        };
        let red = read_pixel(&mut renderer, 4);
        let blue = read_pixel(&mut renderer, 100);
        assert!(red[0] > 240 && red[1] < 8 && red[2] < 8, "{format:?} red plane: {red:?}");
        assert!(blue[2] > 240 && blue[0] < 8 && blue[1] < 8, "{format:?} blue plane: {blue:?}");
        let first = read_pixel(&mut renderer, 32);
        assert!(first.iter().all(|channel| *channel <= 2), "{format:?} flat glass over black should not reflect the blue image elsewhere: {first:?}");
        let green = [0, 255, 0, 255].repeat(8 * 4);
        assert!(renderer.update_media_background(1, 1, 8, 4, &green).unwrap());
        assert_eq!(renderer.sample_count(), 0, "new frame must reset accumulation");
        let second = read_pixel(&mut renderer, 32);
        assert!(second[1] > 30 && second[0] < 8 && second[2] < 8, "stale media contribution: {second:?}");
        for (index, gray) in [0u8, 32, 64, 128, 192, 255].into_iter().enumerate() {
            let pixels = [gray, gray, gray, 255].repeat(8 * 4);
            assert!(renderer.update_media_background(1, index as u64 + 2, 8, 4, &pixels).unwrap());
            let actual = read_pixel(&mut renderer, 100);
            for channel in actual {
                assert!((i16::from(channel) - i16::from(gray)).abs() <= 2,
                    "{format:?} gray {gray} resolved to {actual:?}");
            }
        }
        // Black media isolates the forward UI emitter in reflection history.
        assert!(renderer.update_media_background(1, 10, 8, 4, &[0, 0, 0, 255].repeat(8 * 4)).unwrap());
        renderer.apply_panel_edit(crate::panel::PanelEdit::scalar(crate::panel::Control::ReflectionRoughness, 0.0)).unwrap();
        let snapshot = crate::ui_material::UiMaterialSnapshot {
            glass: Some(crate::glass_surface::GlassSurface { x: 72.0, y: 24.0, width: 32.0, height: 32.0, viewport_width: 128.0, viewport_height: 64.0, corner_radius: 8.0 }),
            emission: Some(crate::ui_material::UiEmission { center: [32.0, 40.0], viewport: [128.0, 64.0], rotation: 0.0, scale: [1.0, 1.0], size: 64.0, power: 100.0 }),
        };
        renderer.set_ui_materials(snapshot).expect("UI snapshot accepted");
        assert!(renderer.scene.primitives.iter().any(|p| p.data[3] == 3001));
        let roi = crate::hybrid_region::glass_region(&renderer.scene, renderer.frame.size).unwrap();
        assert!(roi.origin.0 <= 32 && roi.origin.0 + roi.size.0 > 88);
        renderer.render_into(false, &crate::panel::PanelDraw::default(), 1.0, false, &target, &view).unwrap();
        let samples = renderer.sample_count();
        renderer.set_ui_materials(snapshot).unwrap();
        assert_eq!(renderer.sample_count(), samples, "identical snapshot preserves history");
        let pixel_record = |renderer: &mut Renderer, guide: bool, y: u32| -> f32 {
            let buffer = renderer.device.create_buffer(&wgpu::BufferDescriptor { label: Some("UI reflection pixel"), size: 16, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
            let mut encoder = renderer.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { texture: if guide { &renderer.frame._guides[renderer.last_history] } else { &renderer.frame._reflection[renderer.last_history] }, mip_level: 0, origin: wgpu::Origin3d { x: 32, y, z: 0 }, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: None, rows_per_image: None } },
                wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 });
            renderer.queue.submit([encoder.finish()]);
            let (tx, rx) = std::sync::mpsc::channel();
            buffer.map_async(wgpu::MapMode::Read, .., move |result| { let _ = tx.send(result); });
            renderer.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            rx.recv().unwrap().unwrap();
            let mapped = buffer.get_mapped_range(..).unwrap();
            let offset = if guide { 12 } else { 0 };
            let value = f32::from_ne_bytes(mapped[offset..offset + 4].try_into().unwrap());
            drop(mapped); buffer.unmap(); value
        };
        assert!(pixel_record(&mut renderer, false, 40) > 0.0, "forward source reflected by glass");
        let mut overlap = snapshot;
        overlap.glass = Some(crate::glass_surface::GlassSurface { x: 20.0, y: 28.0, width: 24.0, height: 24.0,
            viewport_width: 128.0, viewport_height: 64.0, corner_radius: 12.0 });
        renderer.set_ui_materials(overlap).unwrap();
        renderer.render_into(false, &crate::panel::PanelDraw::default(), 1.0, false, &target, &view).unwrap();
        assert_eq!(pixel_record(&mut renderer, true, 40), 3001.0, "nearest-hit guide belongs to the front button");
        assert_eq!(pixel_record(&mut renderer, true, 28), 3001.0, "unpressed top edge belongs to the circle");
        assert!(pixel_record(&mut renderer, false, 40) > 0.0, "overlapping XY keeps the front button's reflected source");
        let mut pressed = overlap;
        let glass = pressed.glass.as_mut().unwrap();
        glass.width = 24.0 * 1.06; glass.height = 24.0 * 0.82;
        glass.x = 32.0 - glass.width * 0.5; glass.y = 40.0 - glass.height * 0.5;
        glass.corner_radius = glass.height * 0.5;
        renderer.set_ui_materials(pressed).unwrap();
        renderer.render_into(false, &crate::panel::PanelDraw::default(), 1.0, false, &target, &view).unwrap();
        assert_eq!(pixel_record(&mut renderer, true, 28), 3000.0, "compressed ellipse exposes the rear input at its former top edge");
        assert_eq!(pixel_record(&mut renderer, true, 40), 3001.0, "compressed glass keeps its center and identity");
        assert_contour_glow(&renderer);
        let mut dark = pressed;
        let emission = dark.emission.as_mut().unwrap(); emission.power = 0.0;
        renderer.set_ui_materials(dark).unwrap();
        assert!(renderer.ui_dirty);
        renderer.render_into(false, &crate::panel::PanelDraw::default(), 1.0, false, &target, &view).unwrap();
        assert!(!renderer.ui_dirty);
        assert!(pixel_record(&mut renderer, false, 40).abs() < 1.0e-6, "disabled source clears reflection");
        let mut offscreen = renderer.glass_surface.unwrap(); offscreen.x = 1000.0;
        renderer.set_glass_surface(offscreen).unwrap();
        renderer.render_into(false, &crate::panel::PanelDraw::default(), 1.0, false, &target, &view).unwrap();
        let mut removed = dark; removed.glass = None;
        renderer.set_ui_materials(removed).unwrap();
        assert!(!renderer.glass_visible());
        assert!(renderer.needs_frame(false), "removing the last visible surface schedules clearing");
        renderer.render_into(false, &crate::panel::PanelDraw::default(), 1.0, false, &target, &view).unwrap();
        assert!(pixel_record(&mut renderer, false, 40).abs() < 1.0e-6, "removed surface clears old reflection");
        assert_eq!(pixel_record(&mut renderer, true, 40), 0.0, "removed surface clears old guide");
        // Production-strength direct emitter over black, with both glass surfaces out of view.
        let direct_source = crate::ui_material::UiMaterialSnapshot {
            glass: None,
            emission: Some(crate::ui_material::UiEmission {
                center: [32.7, 40.5], viewport: [128.0, 64.0], rotation: 0.0,
                scale: [1.0, 1.0], size: 36.0, power: 1.8,
            }),
        };
        renderer.set_ui_materials(direct_source).unwrap();
        let near = [43, 44, 45].map(|x| read_pixel(&mut renderer, x));
        let middle = read_pixel(&mut renderer, 49);
        let far = read_pixel(&mut renderer, 53);
        let outside = read_pixel(&mut renderer, 67);
        for pixel in near {
            assert!(pixel.iter().all(|&c| c >= 245), "{format:?} near source: {near:?}");
        }
        for channel in 0..3 {
            assert!(middle[channel] > far[channel] && far[channel] > 0,
                "{format:?} outward SDR falloff: {near:?}, {middle:?}, {far:?}");
            assert!(near[2][channel] > middle[channel], "{format:?} near/middle: {near:?}, {middle:?}");
            assert!(outside[channel] <= 2, "{format:?} outside support: {outside:?}");
        }
        let mut dark_source = direct_source;
        dark_source.emission.as_mut().unwrap().power = 0.0;
        renderer.set_ui_materials(dark_source).unwrap();
        for x in [43, 53] {
            let cleared = read_pixel(&mut renderer, x);
            assert!(cleared.iter().all(|&c| c <= 2), "{format:?} disabled direct source at {x}: {cleared:?}");
        }
        let mut denoise_renderer = pollster::block_on(Renderer::new_shared(&adapter, renderer.device.clone(), renderer.queue.clone(),
            128, 64, format, RenderOptions { max_samples: 8, ..RenderOptions::default() }, false)).unwrap();
        super::denoise_gpu_tests::check(&mut denoise_renderer, &target, &view, format);
        denoise_renderer.finish().unwrap();
        assert!(errors.lock().unwrap().is_empty());
        renderer.finish().expect("GPU finish failed");
        }
    }

    // Sample the production WGSL kernel, independently of tone mapping and
    // glass Monte Carlo noise: equal distances from the contour have equal glow.
    fn assert_contour_glow(renderer: &Renderer) {
        let source = format!("{}\n{}", include_str!("shaders/ui_material.wgsl"), r#"
@group(0) @binding(16) var<storage,read_write> samples: array<vec4f,9>;
fn world_point(q: vec2f) -> vec2f {
    let rot = normalize(ui_material.shape.xy);
    let rotated = vec2f(rot.x*q.x-rot.y*q.y, rot.y*q.x+rot.x*q.y);
    return ui_material.position.xy + rotated*bitcast<vec2f>(ui_material.indices.yz);
}
@compute @workgroup_size(1)
fn probe_contour() {
    let h = ui_material.position.w;
    let s = ui_material.shape.z; let px = 1.0/64.0;
    samples[0] = vec4f(ui_emission_point(world_point(vec2f(h,0.0))),1.0);
    samples[1] = vec4f(ui_emission_point(world_point(vec2f(h+px,0.0))),1.0);
    samples[2] = vec4f(ui_emission_point(world_point(vec2f(h+2.0*px,0.0))),1.0);
    samples[3] = vec4f(ui_emission_point(world_point(vec2f(h+6.0*px,0.0))),1.0);
    samples[4] = vec4f(ui_emission_point(world_point(vec2f(h+10.0*px,0.0))),1.0);
    samples[5] = vec4f(ui_emission_point(world_point(vec2f(h+7.0*px,0.0))),1.0);
    samples[6] = vec4f(ui_emission_point(world_point(vec2f(h+ui_material.glow.z+px,0.0))),1.0);
    samples[7] = vec4f(ui_emission_point(world_point(vec2f(h*0.5,s+2.0*px))),1.0);
    samples[8] = vec4f(ui_emission_point(world_point(vec2f(h,s)+vec2f(2.0*px*0.70710678118))),1.0);
}"#);
        let device = &renderer.device;
        let stage = wgpu::ShaderStages::COMPUTE;
        let bindings = layout(device, vec![
            entry(15, stage, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: std::num::NonZeroU64::new(64) }),
            entry(16, stage, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: false }, has_dynamic_offset: false, min_binding_size: std::num::NonZeroU64::new(144) }),
        ]);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("contour glow regression"), source: wgpu::ShaderSource::Wgsl(source.into()) });
        let pipeline = compute_pipeline(device, &bindings, &module, "probe_contour");
        let output = device.create_buffer(&wgpu::BufferDescriptor { label: Some("contour samples"), size: 144, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false });
        let readback = device.create_buffer(&wgpu::BufferDescriptor { label: Some("contour readback"), size: 144, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let material = crate::ui_material::GpuUiMaterial::from_snapshot(crate::ui_material::UiMaterialSnapshot {
            glass: None,
            emission: Some(crate::ui_material::UiEmission {
                center: [32.0, 40.0], viewport: [128.0, 64.0], rotation: 0.43,
                scale: [1.18, 0.79], size: 36.0, power: 1.8,
            }),
        }, 7);
        let uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("transformed contour material"), size: 64, usage: wgpu::BufferUsages::UNIFORM, mapped_at_creation: true });
        uniform.get_mapped_range_mut(..).unwrap().copy_from_slice(bytemuck::bytes_of(&material));
        uniform.unmap();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("contour regression"), layout: &bindings, entries: &[
            wgpu::BindGroupEntry { binding: 15, resource: uniform.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 16, resource: output.as_entire_binding() },
        ] });
        let mut encoder = device.create_command_encoder(&Default::default());
        { let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline); pass.set_bind_group(0, &group, &[]); pass.dispatch_workgroups(1, 1, 1); }
        encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, 144);
        renderer.queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        readback.map_async(wgpu::MapMode::Read, .., move |result| { let _ = tx.send(result); });
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap(); rx.recv().unwrap().unwrap();
        let data = readback.get_mapped_range(..).unwrap();
        let value = |i: usize| f32::from_ne_bytes(data[i*16..i*16+4].try_into().unwrap());
        assert!((material.glow[2]*64.0 - 21.6).abs() < 1.0e-4);
        assert!(value(0) > 1.0 && value(1) > 1.0, "near-source HDR: {} {}", value(0), value(1));
        for (a, b) in [(0, 1), (1, 2), (2, 3), (3, 5), (5, 4)] {
            assert!(value(a) > value(b), "outward falloff at {a}/{b}: {} {}", value(a), value(b));
        }
        assert!(value(4) > 0.0 && value(5) > 0.0, "light extends beyond the former 6.48px support");
        assert_eq!(value(6), 0.0, "outside the new support is dark");
        assert!((value(2)-value(7)).abs() < value(2)*0.001, "tip and side share contour falloff");
        assert!((value(2)-value(8)).abs() < value(2)*0.001, "corner is radial without a directional spike");
        drop(data); readback.unmap();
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
    fn material_controls_are_bounded() {
        for (current, min, max) in [
            (crate::scene::GLASS_ROUGHNESS_DEFAULT, GLASS_ROUGHNESS_MIN, GLASS_ROUGHNESS_MAX),
        ] {
            assert_eq!(adjusted_material_value(current, -10.0, min, max), Some(min));
            assert_eq!(adjusted_material_value(current, 10.0, min, max), Some(max));
            assert_eq!(adjusted_material_value(current, f32::NAN, min, max), None);
            assert_eq!(adjusted_material_value(f32::NAN, 0.02, min, max), None);
            assert!((adjusted_material_value(current, 0.02, min, max).unwrap()-(current+0.02)).abs() < 1.0e-6);
        }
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
    fn display_defaults_and_resource_graph() {
        let defaults = crate::panel::PanelValues::default();
        let quality = TraceQuality::default();
        assert_eq!(defaults.reflection_strength, 0.04);
        assert_eq!(defaults.background_blur, 0.0);
        assert_eq!(defaults.glass_opacity, 0.0);
        assert_eq!(defaults.sharpen, 2.0);
        assert!(!defaults.denoise);
        assert_eq!(defaults.glass_edge_width, crate::scene::GLASS_EDGE_WIDTH_DEFAULT);
        assert_eq!(defaults.glass_samples, quality.glass_samples());
        assert_eq!(defaults.roulette_start, quality.roulette_start());
        assert_eq!(defaults.roulette_variance, quality.roulette_variance());
        assert_eq!(history_target(0, false), 0);
        assert_eq!(submitted_sequence(42, false), 42);
    }
    #[test]
    fn motion_transitions_and_seed_are_independent_of_static_limit() {
        assert!(needs_trace(true, true, 256, 256));
        assert!(needs_trace(false, true, 256, 256));
        assert!(!needs_trace(false, false, 256, 256));
        assert!(needs_trace(false, false, 255, 256));
        assert_eq!(submitted_sequence(7, true), 8);
        assert_eq!(submitted_sequence(7, false), 7);
        assert_eq!(submitted_sequence(u32::MAX, true), 0);
        // Dynamic path batches remain fresh after the static convergence limit.
        assert_eq!(AntiAliasing::default().frame_budget(0, 256), 8);
    }
    #[test]
    fn preview_budget_is_bounded_by_remaining_paths() {
        let frozen = phase_step(4.5, 0.0, 2.0);
        assert_eq!(frozen, 4.5);
        assert_eq!(phase_step(frozen, 1.0, 0.0), frozen);
        assert_eq!(phase_step(frozen, 1.0, 2.0), 6.5);
        assert_eq!(phase_step(frozen, 1.0, 1.0), frozen+1.0);
        let after_four = history_target(1, true);
        let after_one_more = history_target(after_four, true);
        assert_eq!((after_four, after_one_more), (0, 1));
        assert_eq!(history_target(after_one_more, false), after_one_more);
        let aa = AntiAliasing::default();
        assert_eq!(aa.frame_budget(0, 512), 8);
        assert_eq!(aa.frame_budget(8, 512), 8);
        assert_eq!(aa.frame_budget(0, 1), 1);
        assert_eq!(aa.frame_budget(510, 512), 2);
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
    fn raster_scratch_precedes_its_denoise_reuse() {
        let source = include_str!("renderer.rs");
        let render = source.split("pub fn render(").nth(1).unwrap().split("pub fn finish(").next().unwrap();
        assert!(render.find("self.frame.background.encode(").unwrap() < render.find("&self.pipelines.seed").unwrap());
        assert!(render.find("&self.pipelines.seed").unwrap() < render.find("&self.pipelines.trace").unwrap());
        assert!(render.find("&self.pipelines.trace").unwrap() < render.find("&self.pipelines.filter_small").unwrap());
        assert!(render.contains("if seed {"));
        assert!(source.contains("scene, size, &f[0])"));
    }
    #[test]
    fn coverage_changes_invalidate_cached_background() {
        let source = include_str!("renderer.rs");
        let aa = source.split("Control::AntiAlias =>").nth(1).unwrap().split("Control::AaSamples =>").next().unwrap();
        assert!(aa.contains("self.frame.background.invalidate()"));
        let defaults = source.split("Control::Defaults =>").nth(1).unwrap().split("Ok(())").next().unwrap();
        assert!(defaults.contains("self.frame.background.invalidate()"));
    }
    #[test]
    fn background_mesh_dirty_is_independent_of_glass_and_fog() {
        let source = include_str!("renderer.rs");
        let render = source.split("pub fn render(").nth(1).unwrap().split("pub fn finish(").next().unwrap();
        assert!(render.contains("pose_changed && self.scene.last_pose_affects_background()"));
        assert!(render.contains("if self.background_geometry_dirty {\n            self.frame.background.refresh"));
        assert!(render.contains("} else if fog_changed {\n            self.frame.background.invalidate();"));
        let edits = source.split("if let Some(target) = edit.control.ramp_target()").nth(1).unwrap().split("pub fn set_scene_time").next().unwrap();
        assert!(edits.split("if ramps.set(target, ramp)").nth(1).unwrap().split("return Ok(())").next().unwrap().contains("self.background_geometry_dirty = true"));
        assert!(edits.split("if lighting != previous").nth(1).unwrap().split("self.reset_samples()").next().unwrap().contains("self.background_geometry_dirty = true"));
        let defaults = edits.split("Control::Defaults =>").nth(1).unwrap();
        assert!(defaults.contains("if self.scene.set_ramps(ramps.scene) { self.geometry_dirty = true; self.background_geometry_dirty = true"));
        assert!(defaults.contains("if lighting != previous { self.geometry_dirty = true; self.background_geometry_dirty = true"));
        for control in ["EdgeWidth", "ReflectionStrength", "ReflectionRoughness"] {
            let branch = edits.split(&format!("Control::{control} =>")).nth(1).unwrap().split("\n            Control::").next().unwrap();
            assert!(!branch.contains("background_geometry_dirty"));
        }
    }
    #[test]
    fn flow_transport_precedes_all_fog_consumers_and_commits_after_validation() {
        let source = include_str!("renderer.rs");
        let render = source.split("pub fn render(").nth(1).unwrap().split("pub fn finish(").next().unwrap();
        assert!(render.contains("let fog_changed = lighting_changed || flow_step.is_some()"));
        let order = [".flow.encode_advect(", ".flow.encode_compose(", ".background.encode(", "&self.pipelines.trace", "self.queue.submit(Some(commands))", "self.buffers.fog.flow.commit()", "self.buffers.fog.clock.commit(step)"];
        for pair in order.windows(2) { assert!(render.find(pair[0]).unwrap() < render.find(pair[1]).unwrap()); }
        assert!(render.rfind("self.device.poll(").unwrap() < render.find("self.buffers.fog.flow.commit()").unwrap());
        assert!(source.contains("self.buffers.fog.clock.plan(self.scene_seconds).is_some()"));
        let resize = source.split("pub fn resize(").nth(1).unwrap().split("fn glass_visible(").next().unwrap();
        assert!(!resize.contains("clock.reset()"));
        assert!(!resize.contains("SceneBuffers::new"));
        let defaults = source.split("Control::Defaults =>").nth(1).unwrap().split("Ok(())").next().unwrap();
        assert!(defaults.contains("self.buffers.fog.clock.reset()"));
    }
    #[test]
    fn moving_background_refresh_preserves_dynamic_history() {
        let dynamic = history_plan(true, true, true, hybrid_history_changed(true, true, true), true, 1.0/60.0, 0.1);
        assert!(!dynamic.reset);
        assert_eq!(dynamic.mode, 2);
        let still = history_plan(true, false, false, hybrid_history_changed(false, true, false), true, 1.0/60.0, 0.0);
        assert!(still.reset);
    }
    #[test]
    fn options_and_frame_budget() {
        let limits = wgpu::Limits::downlevel_defaults();
        let options = RenderOptions::default();
        assert!(options.validate().is_ok());
        assert_eq!(frame_size(1280, 800, &options, &limits).unwrap(), (1280, 800));
        assert!(frame_size(0, 800, &options, &limits).is_err());
        assert!(RenderOptions { render_scale: f32::NAN, ..options }.validate().is_err());
        assert!(RenderOptions { max_samples: 0, ..options }.validate().is_err());
        let mut large = limits; large.max_texture_dimension_2d = 16384;
        assert!(frame_size(16384, 16384, &options, &large).is_err());
        // Raster/seed complete before denoise reuses the same HDR scratch.
        assert!(frame_size(3840, 2160, &options, &large).is_ok());
        assert!(frame_size(5120, 2880, &options, &large).is_err());
        let half = RenderOptions { render_scale: 0.5, ..options };
        assert_eq!(frame_size(1280, 800, &half, &large).unwrap(), (640, 400));
    }
}
