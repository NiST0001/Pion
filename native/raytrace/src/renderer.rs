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
    min: [f32; 3],
    size: [f32; 3],
}
struct SceneBuffers {
    fog: GpuFog,
    primitives: wgpu::Buffer,
    nodes: wgpu::Buffer,
    materials: wgpu::Buffer,
    lights: wgpu::Buffer,
}
struct FrameResources {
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
    extract_filtered: wgpu::BindGroup,
    horizontal: wgpu::BindGroup,
    vertical: wgpu::BindGroup,
    resolve: [wgpu::BindGroup; 2],
    resolve_filtered: [wgpu::BindGroup; 2],
    size: (u32, u32),
    half: (u32, u32),
}

pub struct Renderer {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipelines: Pipelines,
    uniform: wgpu::Buffer,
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
    glass_color: [f32; 3],
    glass_opacity: f32,
    sharpen: f32,
    geometry_dirty: bool,
    panel_gpu: Option<crate::panel_gpu::PanelGpu>,
    materials_dirty: bool,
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
}
impl Renderer {
    pub async fn new(instance: wgpu::Instance, surface: wgpu::Surface<'static>, width: u32, height: u32, options: RenderOptions) -> Result<Self, String> {
        options.validate()?;
        let adapter = instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
            ..Default::default()
        }).await.map_err(|e| format!("Vulkan adapter: {e}"))?;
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
            || !fog_features.allowed_usages.contains(wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING) {
            return Err("filterable Rgba16Float fog volume unavailable".into());
        }
        let limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        if limits.max_texture_dimension_3d < 80 {
            return Err("3D fog volume dimensions unavailable".into());
        }
        let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("pion-raytrace-only"), required_features: wgpu::Features::empty(),
            required_limits: limits, ..Default::default()
        }).await.map_err(|e| format!("GPU device: {e}"))?;
        let errors = Arc::new(Mutex::new(None));
        let report = errors.clone();
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| record_error(&report, format!("GPU error: {error}"))));
        let report = errors.clone();
        device.set_device_lost_callback(move |reason, message| {
            if reason != wgpu::DeviceLostReason::Destroyed { record_error(&report, format!("device lost ({reason:?}): {message}")); }
        });
        let caps = surface.get_capabilities(&adapter);
        let format = [wgpu::TextureFormat::Bgra8UnormSrgb, wgpu::TextureFormat::Rgba8UnormSrgb,
            wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Rgba8Unorm]
            .into_iter().find(|format| caps.formats.contains(format))
            .ok_or("surface has no supported SDR 8-bit color format")?;
        if !caps.present_modes.contains(&wgpu::PresentMode::Fifo) { return Err("FIFO presentation unavailable".into()); }
        let mut config = surface.get_default_config(&adapter, width.max(1), height.max(1)).ok_or("surface configuration unavailable")?;
        config.format = format;
        config.present_mode = wgpu::PresentMode::Fifo;
        config.desired_maximum_frame_latency = 2;
        config.alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) { wgpu::CompositeAlphaMode::Opaque } else { *caps.alpha_modes.first().ok_or("surface alpha mode unavailable")? };
        let size = frame_size(width, height, &options, &device.limits())?;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        surface.configure(&device, &config);
        let pipelines = Pipelines::new(&device, format);
        let uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("raytrace-uniform"), size: std::mem::size_of::<GpuUniforms>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let scene = Scene::reference(true);
        scene.validate()?;
        let buffers = SceneBuffers::new(&device, &queue, &scene)?;
        let glow_ramp = crate::ramps::RampSet::default().glow;
        let glow_profile = storage(&device, "glow-ramp", &crate::glow_ramp::samples(&glow_ramp))?;
        let frame = FrameResources::new(&device, &pipelines, &uniform, &buffers, &glow_profile, size);
        if let Some(error) = scope.pop().await { return Err(format!("GPU initialization validation: {error}")); }
        eprintln!("[pion-raytrace] {:?} {:?}; {} primitives; GPU shader BVH, no hardware ray-query feature", info.backend, info.device_type, scene.primitives.len());
        let defaults = crate::panel::PanelValues::default();
        Ok(Self { surface, device, queue, config, pipelines, uniform, glow_profile, glow_ramp, scene, buffers, frame, errors, options, samples: 0, glass: defaults.glass, bloom: defaults.bloom, exposure_ev: defaults.exposure, reflection_strength: defaults.reflection_strength, glass_roughness: defaults.reflection_roughness, background_blur: defaults.background_blur, glass_edge_width: defaults.glass_edge_width, glass_color: defaults.glass_color, glass_opacity: defaults.glass_opacity, sharpen: defaults.sharpen, geometry_dirty: false, panel_gpu: None, materials_dirty: false,
            interaction: Interaction::default(), scene_seconds: 0.0, submitted_scene_seconds: 0.0,
            source_seconds: 0.0, aa: AntiAliasing::default(), scene_dirty: false, last_history: 1, live_budget: 0,
            denoise: defaults.denoise, quality: TraceQuality::default(), was_moving: false, trace_sequence: 0, last_trace_time: None,
            capture_supported: caps.usages.contains(wgpu::TextureUsages::COPY_SRC), capture_pending: None,
            capture_buffer: None, capture_unknown: None, capture_requested: false })
    }
    pub(crate) fn request_capture(&mut self, options: crate::capture::CaptureOptions) -> Result<(), String> {
        if self.capture_requested { return Err("capture already requested".into()); }
        if !self.capture_supported { return Err("surface COPY_SRC unavailable".into()); }
        if let Some((w, h)) = options.expected_size { crate::capture::layout(w, h)?; }
        options.validate_path()?;
        self.check_error()?;
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        self.config.usage |= wgpu::TextureUsages::COPY_SRC;
        self.surface.configure(&self.device, &self.config);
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
        self.config.width = width; self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        self.end_drag(false);
        self.frame = FrameResources::new(&self.device, &self.pipelines, &self.uniform, &self.buffers, &self.glow_profile, size);
        self.last_history = 1;
        self.reset_samples();
        if let Some(error) = pollster::block_on(scope.pop()) { return Err(format!("resize validation: {error}")); }
        Ok(())
    }
    pub fn needs_samples(&self) -> bool { self.samples < self.options.max_samples }
    pub fn needs_frame(&self, moving: bool) -> bool { needs_trace(moving, self.was_moving, self.samples, self.options.max_samples) }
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
                    self.geometry_dirty = true; self.materials_dirty = true; self.reset_samples();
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
                if self.scene.set_parameters(parameters) {
                    self.geometry_dirty = true; self.materials_dirty = true;
                    self.reset_samples();
                }
            }
            Control::AntiAlias => { if self.aa.set_enabled(boolean()?) { self.reset_samples(); } }
            Control::AaSamples => {
                if value.fract() != 0.0 || !(1.0..=16.0).contains(&value) { return Err("background paths per frame must be an integer from 1 to 16".into()); }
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
                let ramps = crate::ramps::RampSet::default();
                if self.scene.set_ramps(ramps.scene) { self.geometry_dirty = true; self.materials_dirty = true; }
                self.glow_ramp = ramps.glow;
                self.queue.write_buffer(&self.glow_profile, 0, bytemuck::cast_slice(&crate::glow_ramp::samples(&self.glow_ramp)));
                if self.scene.set_parameters(SceneParameters::default()) { self.geometry_dirty = true; self.materials_dirty = true; }
                if !self.glass { self.toggle_glass()?; }
                self.geometry_dirty |= self.scene.set_glass_edge_width(self.glass_edge_width);
                self.materials_dirty |= self.scene.set_glass_reflectance(self.reflection_strength);
                self.materials_dirty |= self.scene.set_glass_roughness(self.glass_roughness);
                self.reset_samples();
            }
        }
        Ok(())
    }
    pub fn set_scene_time(&mut self, seconds: f64) {
        if !seconds.is_finite() || seconds < self.source_seconds { return; }
        let next = phase_step(self.scene_seconds, seconds-self.source_seconds, self.scene.parameters.motion_speed);
        self.source_seconds = seconds;
        if !self.is_dragging() && next != self.scene_seconds {
            self.scene_seconds = next;
            self.scene_dirty = true;
        }
    }
    pub fn begin_drag(&mut self, uv: [f32; 2], grab_radius: f32) -> bool {
        let aspect = self.frame.size.0 as f32/self.frame.size.1 as f32;
        let began = self.samples > 0 && world_from_uv(uv, aspect)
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
    pub fn motion_running(&self) -> bool { self.scene.parameters.motion_speed > 0.0 }
    pub fn toggle_glass(&mut self) -> Result<(), String> {
        self.end_drag(false);
        let mut scene = Scene::reference(!self.glass);
        scene.set_parameters(self.scene.parameters);
        scene.set_ramps(self.scene.ramps);
        scene.set_glass_edge_width(self.glass_edge_width);
        scene.set_pose(self.scene_seconds, self.interaction.offsets());
        scene.set_glass_reflectance(self.reflection_strength);
        scene.set_glass_roughness(self.glass_roughness);
        scene.validate()?;
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let buffers = SceneBuffers::new(&self.device, &self.queue, &scene)?;
        let frame = FrameResources::new(&self.device, &self.pipelines, &self.uniform, &buffers, &self.glow_profile, self.frame.size);
        if let Some(error) = pollster::block_on(scope.pop()) { return Err(format!("scene validation: {error}")); }
        self.interaction.retire_missing_selection(&scene);
        self.glass = !self.glass; self.scene = scene; self.buffers = buffers; self.frame = frame;
        self.last_history = 1; self.scene_dirty = false; self.materials_dirty = false; self.geometry_dirty = false;
        self.reset_samples();
        Ok(())
    }
    pub fn status(&self) -> String {
        let selected = self.interaction.selected().map(|id| self.scene.object_label(id)).unwrap_or_else(|| "none".into());
        let filter = if self.denoise { if self.was_moving { "temporal+spatial" } else { "spatial" } } else { "off" };
        let glass_paths = self.quality.glass_samples();
        let roulette = if self.quality.roulette_enabled() { format!("on from {}", self.quality.roulette_start()) } else { "off".into() };
        let glass_sampling = if !self.glass { "glass inactive".into() }
            else { format!("center-glass {} spp/frame, target {} spp", glass_paths, self.aa.glass_target(self.options.max_samples, glass_paths)) };
        let tint = self.glass_color.map(|channel| (channel.clamp(0.0, 1.0)*255.0).round() as u8);
        let sampling = if self.live_budget > 0 { format!("live {} base spp/frame, {glass_sampling}, seq {} | denoise {filter}", self.live_budget, self.trace_sequence) }
            else { format!("{} / {} base spp, {glass_sampling} | denoise {filter}", self.samples, self.options.max_samples) };
        let params = self.scene.parameters;
        let extra = format!(" | AA {} {}x k{:.2} threshold{:.3} radius{:.1} | curve {:.2}/{:.2}/{:.2} particle {:.2}/{:.2}/{:.2} speed {:.2}",
            if self.aa.enabled { "on" } else { "off" }, self.aa.effective_samples(), self.aa.strength, self.aa.threshold, self.aa.radius,
            params.curve_brightness, params.curve_width, params.curve_saturation, params.particle_brightness, params.particle_size, params.particle_saturation, params.motion_speed);
        format!("{sampling} | {}x{} trace ({:.2}x) | glass {} F0 {:.2} rough {:.0}% blur {:.0}% rim {:.3} tint #{:02X}{:02X}{:02X} opacity {:.0}% | sharp {:.2} | bloom {} | RR {roulette} var {:.2} | EV {:+.2} | t {:.2} | {}{}", self.frame.size.0, self.frame.size.1, self.options.render_scale, if self.glass { "on" } else { "off" }, self.reflection_strength, self.glass_roughness*100.0, self.background_blur*100.0, self.glass_edge_width, tint[0], tint[1], tint[2], self.glass_opacity*100.0, self.sharpen, if self.bloom { "on" } else { "off" }, self.quality.roulette_variance(), self.exposure_ev, self.submitted_scene_seconds, if self.is_dragging() { "drag: " } else { "selected: " }, format!("{selected}{extra}"))
    }
    pub fn render(&mut self, moving: bool, panel: &crate::panel::PanelDraw, scale: f32, forced_colors: bool) -> Result<(), String> {
        self.check_error()?;
        if forced_colors && self.capture_pending.is_some() { return Err("capture disabled in forced colors".into()); }
        // Acquisition has submitted no new work. An explicitly stale/lost
        // swapchain can be reconfigured once without replaying a sample.
        let mut attempt = 0;
        let target = loop {
            match self.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(frame) | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => break frame,
                status if may_reconfigure(&status, attempt) => {
                    eprintln!("[pion-raytrace] stale surface; reconfigure once before new submission");
                    self.surface.configure(&self.device, &self.config);
                    attempt += 1;
                }
                status => return Err(format!("surface acquisition stopped: {status:?}")),
            }
        };
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        if !panel.commands.is_empty() {
            let gpu = self.panel_gpu.get_or_insert_with(|| crate::panel_gpu::PanelGpu::new(&self.device, self.config.format));
            if let Err(error) = gpu.prepare(&self.device, &self.queue, panel, (self.config.width, self.config.height), scale) {
                let _ = pollster::block_on(scope.pop());
                return Err(error);
            }
        }
        if forced_colors {
            let view = target.texture.create_view(&Default::default());
            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("panel-forced-colors") });
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("panel-forced-colors"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                    ..Default::default()
                });
                if !panel.commands.is_empty() { if let Some(gpu) = &self.panel_gpu { gpu.paint(&mut pass); } }
            }
            self.queue.submit(Some(encoder.finish()));
            self.queue.present(target);
            if let Some(error) = pollster::block_on(scope.pop()) { return Err(format!("frame validation: {error}")); }
            self.device.poll(wgpu::PollType::Poll).map_err(|e| format!("GPU poll: {e}"))?;
            return self.check_error();
        }
        let now = Instant::now();
        let mut changed = false;
        let mut motion_pixels = 0.0;
        if self.scene_dirty || self.geometry_dirty {
            let pose_changed = self.scene.set_pose(self.scene_seconds, self.interaction.offsets());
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
        if changed {
            self.buffers.fog.upload(&self.queue, &self.scene);
        }
        let elapsed = self.last_trace_time.map_or(0.0, |previous| now.duration_since(previous).as_secs_f64());
        let plan = history_plan(self.samples > 0, moving, self.was_moving, changed && !moving,
            self.denoise, elapsed, motion_pixels);
        if plan.reset { self.reset_samples(); }
        let take_sample = moving || self.needs_samples();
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
            counts: [self.scene.primitives.len() as u32, self.scene.nodes.len() as u32, self.scene.lights.len() as u32, u32::from(!self.config.format.is_srgb())],
            temporal: [self.trace_sequence, plan.mode, DYNAMIC_HISTORY_PATHS, u32::from(self.denoise)],
            reuse: [plan.retention, 0.002, 0.95, self.quality.roulette_variance()],
            quality: [if self.glass { self.quality.glass_samples() as f32 } else { 0.0 }, self.quality.active_roulette_start() as f32, self.sharpen, aa[0]],
            glass: [pion_ui::color::srgb_to_linear(self.glass_color[0]), pion_ui::color::srgb_to_linear(self.glass_color[1]), pion_ui::color::srgb_to_linear(self.glass_color[2]), self.glass_opacity],
            post: [32.0*self.background_blur*self.background_blur*self.options.render_scale, aa[1], aa[2], aa[3]],
            fog_min: [self.buffers.fog.min[0], self.buffers.fog.min[1], self.buffers.fog.min[2], 80.0],
            fog_size: [self.buffers.fog.size[0], self.buffers.fog.size[1], self.buffers.fog.size[2], 0.9],
        };
        self.queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniforms));
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("raytrace-frame") });
        if take_sample {
            compute(&mut encoder, &self.pipelines.trace, &self.frame.trace[output], self.frame.size);
        }
        if self.glass && self.background_blur > 0.0 {
            compute(&mut encoder, &self.pipelines.background_downsample, &self.frame.background_downsample[output], self.frame.half);
            compute(&mut encoder, &self.pipelines.background_h, &self.frame.background_h, self.frame.half);
            compute(&mut encoder, &self.pipelines.background_v, &self.frame.background_v, self.frame.half);
        }
        compute(&mut encoder, &self.pipelines.composite, &self.frame.composite[output], self.frame.size);
        if self.denoise {
            compute(&mut encoder, &self.pipelines.filter_small, &self.frame.denoise_first[output], self.frame.size);
            compute(&mut encoder, &self.pipelines.filter_wide, &self.frame.denoise_second[output], self.frame.size);
        }
        // Filter display copies only: HDR history keeps its original temporal/statistical meaning.
        if self.bloom {
            let extract = if self.denoise { &self.frame.extract_filtered } else { &self.frame.extract };
            compute(&mut encoder, &self.pipelines.extract, extract, self.frame.half);
            compute(&mut encoder, &self.pipelines.horizontal, &self.frame.horizontal, self.frame.half);
            compute(&mut encoder, &self.pipelines.vertical, &self.frame.vertical, self.frame.half);
        }
        let view = target.texture.create_view(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("raytrace-resolve"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipelines.resolve);
            pass.set_bind_group(0, if self.denoise { &self.frame.resolve_filtered[output] } else { &self.frame.resolve[output] }, &[]);
            pass.draw(0..3, 0..1);
            if !panel.commands.is_empty() { if let Some(gpu) = &self.panel_gpu { gpu.paint(&mut pass); } }
        }
        let capture_now = self.capture_pending.as_ref().is_some_and(|request| {
            !moving && self.samples.saturating_add(if take_sample { budget } else { 0 }) >= self.options.max_samples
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
                wgpu::TexelCopyTextureInfo { texture: &target.texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(self.config.height) } },
                wgpu::Extent3d { width: self.config.width, height: self.config.height, depth_or_array_layers: 1 },
            );
            self.capture_buffer = Some(buffer);
        }
        self.queue.submit(Some(encoder.finish()));
        let capture_rx = if capture_now {
            let (tx, rx) = std::sync::mpsc::channel();
            self.capture_buffer.as_ref().expect("capture buffer retained").slice(..).map_async(wgpu::MapMode::Read, move |result| { let _ = tx.send(result); });
            Some(rx)
        } else { None };
        if take_sample {
            self.trace_sequence = submitted_sequence(self.trace_sequence, take_sample);
            self.last_trace_time = Some(now);
        }
        self.queue.present(target);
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
            self.device.poll(wgpu::PollType::Poll).map_err(|e| format!("GPU poll: {e}"))?;
            self.check_error()?;
        }
        if take_sample {
            self.samples = self.samples.saturating_add(budget); self.last_history = output;
            self.submitted_scene_seconds = self.scene_seconds; self.was_moving = moving;
        }
        self.live_budget = if moving && take_sample { budget } else { 0 };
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
    // Budget is explicit; rejected dimensions are never silently downscaled.
    let bytes = size.0 as u64*size.1 as u64*120 + size.0.div_ceil(2) as u64*size.1.div_ceil(2) as u64*24;
    if bytes > 1024*1024*1024 { return Err("HDR frame resources exceed the prototype's 1 GiB budget; choose an explicit render scale".into()); }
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
        let view = texture.create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("fog-linear"), address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge, address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let mut fog = Self { texture, view, sampler, min: volume.min, size: volume.size };
        fog.write(queue, &volume);
        fog
    }
    fn write(&mut self, queue: &wgpu::Queue, volume: &crate::volume::FogVolume) {
        let [width, height, depth] = volume.dimensions;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &self.texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &volume.half_bytes(),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 8), rows_per_image: Some(height) },
            wgpu::Extent3d { width, height, depth_or_array_layers: depth },
        );
        self.min = volume.min;
        self.size = volume.size;
    }
    fn upload(&mut self, queue: &wgpu::Queue, scene: &Scene) {
        let volume = crate::volume::FogVolume::build(&scene.primitives, &scene.materials, &scene.fog);
        self.write(queue, &volume);
    }
}
impl SceneBuffers {
    fn upload(&self, queue: &wgpu::Queue, scene: &Scene) {
        queue.write_buffer(&self.primitives, 0, bytemuck::cast_slice(&scene.primitives));
        queue.write_buffer(&self.nodes, 0, bytemuck::cast_slice(&scene.nodes));
        if !scene.lights.is_empty() { queue.write_buffer(&self.lights, 0, bytemuck::cast_slice(&scene.lights)); }
    }
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene) -> Result<Self, String> {
        Ok(Self { fog: GpuFog::new(device, queue, scene), primitives: storage(device, "primitives", &scene.primitives)?, nodes: storage(device, "BVH", &scene.nodes)?, materials: storage(device, "materials", &scene.materials)?, lights: {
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
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let compute_stage = wgpu::ShaderStages::COMPUTE;
        let fragment_stage = wgpu::ShaderStages::FRAGMENT;
        let mut entries = vec![uniform_entry(compute_stage)];
        for binding in 1..=4 { entries.push(entry(binding, compute_stage, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None })); }
        entries.push(texture_entry(5, compute_stage)); entries.push(image_entry(6, wgpu::TextureFormat::Rgba32Float));
        entries.push(image_entry(7, wgpu::TextureFormat::Rgba32Float)); entries.push(texture_entry(8, compute_stage));
        entries.push(texture_entry(9, compute_stage)); entries.push(image_entry(10, wgpu::TextureFormat::Rgba32Float));
        entries.push(entry(11, compute_stage, wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D3, multisampled: false }));
        entries.push(entry(12, compute_stage, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)));
        let trace_layout = layout(device, entries);
        let trace_module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("trace"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/trace.wgsl").into()) });
        let trace = compute_pipeline(device, &trace_layout, &trace_module, "main");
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
            texture_entry(2, compute_stage), image_entry(3, wgpu::TextureFormat::Rgba16Float)]);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("denoise"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/denoise.wgsl").into()) });
        let filter_small = compute_pipeline(device, &denoise_layout, &module, "filter_small");
        let filter_wide = compute_pipeline(device, &denoise_layout, &module, "filter_wide");
        Self { trace, trace_layout, bloom_layout, glow_layout, extract, horizontal, vertical, resolve, resolve_layout,
            glass_layout, background_downsample, background_h, background_v, composite, denoise_layout, filter_small, filter_wide }
    }
}
fn image(device: &wgpu::Device, size: (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor { label: Some("raytrace-offscreen"), size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING, view_formats: &[] })
}
fn bind(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, resources: Vec<wgpu::BindingResource<'_>>) -> wgpu::BindGroup {
    let entries: Vec<_> = resources.into_iter().enumerate().map(|(binding, resource)| wgpu::BindGroupEntry { binding: binding as u32, resource }).collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("raytrace-resources"), layout, entries: &entries })
}
impl FrameResources {
    fn new(device: &wgpu::Device, pipelines: &Pipelines, uniform: &wgpu::Buffer, buffers: &SceneBuffers, glow_profile: &wgpu::Buffer, size: (u32, u32)) -> Self {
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
        let trace = std::array::from_fn(|i| bind(device, &pipelines.trace_layout, vec![uniform.as_entire_binding(),
            buffers.primitives.as_entire_binding(), buffers.nodes.as_entire_binding(), buffers.materials.as_entire_binding(),
            buffers.lights.as_entire_binding(), wgpu::BindingResource::TextureView(&h[1-i]),
            wgpu::BindingResource::TextureView(&h[i]), wgpu::BindingResource::TextureView(&g[i]),
            wgpu::BindingResource::TextureView(&g[1-i]), wgpu::BindingResource::TextureView(&r[1-i]),
            wgpu::BindingResource::TextureView(&r[i]), wgpu::BindingResource::TextureView(&buffers.fog.view),
            wgpu::BindingResource::Sampler(&buffers.fog.sampler)]));
        let denoise_first = std::array::from_fn(|i| bind(device, &pipelines.denoise_layout, vec![uniform.as_entire_binding(),
            wgpu::BindingResource::TextureView(&c), wgpu::BindingResource::TextureView(&g[i]),
            wgpu::BindingResource::TextureView(&f[0])]));
        let denoise_second = std::array::from_fn(|i| bind(device, &pipelines.denoise_layout, vec![uniform.as_entire_binding(),
            wgpu::BindingResource::TextureView(&f[0]), wgpu::BindingResource::TextureView(&g[i]),
            wgpu::BindingResource::TextureView(&f[1])]));
        let background_downsample = std::array::from_fn(|i| bind(device, &pipelines.bloom_layout, vec![uniform.as_entire_binding(), wgpu::BindingResource::TextureView(&h[i]), wgpu::BindingResource::TextureView(&b[0])]));
        let background_h = bind(device, &pipelines.bloom_layout, vec![uniform.as_entire_binding(), wgpu::BindingResource::TextureView(&b[0]), wgpu::BindingResource::TextureView(&b[1])]);
        let background_v = bind(device, &pipelines.bloom_layout, vec![uniform.as_entire_binding(), wgpu::BindingResource::TextureView(&b[1]), wgpu::BindingResource::TextureView(&b[0])]);
        let composite = std::array::from_fn(|i| bind(device, &pipelines.glass_layout, vec![uniform.as_entire_binding(), wgpu::BindingResource::TextureView(&h[i]), wgpu::BindingResource::TextureView(&c), wgpu::BindingResource::TextureView(&r[i]), wgpu::BindingResource::TextureView(&g[i]), wgpu::BindingResource::TextureView(&b[0])]));
        let extract = bind(device, &pipelines.glow_layout, vec![uniform.as_entire_binding(), wgpu::BindingResource::TextureView(&c), wgpu::BindingResource::TextureView(&b[0]), glow_profile.as_entire_binding()]);
        let extract_filtered = bind(device, &pipelines.glow_layout, vec![uniform.as_entire_binding(),
            wgpu::BindingResource::TextureView(&f[1]), wgpu::BindingResource::TextureView(&b[0]), glow_profile.as_entire_binding()]);
        let horizontal = bind(device, &pipelines.glow_layout, vec![uniform.as_entire_binding(),
            wgpu::BindingResource::TextureView(&b[0]), wgpu::BindingResource::TextureView(&b[1]), glow_profile.as_entire_binding()]);
        let vertical = bind(device, &pipelines.glow_layout, vec![uniform.as_entire_binding(),
            wgpu::BindingResource::TextureView(&b[1]), wgpu::BindingResource::TextureView(&b[2]), glow_profile.as_entire_binding()]);
        let resolve = std::array::from_fn(|i| bind(device, &pipelines.resolve_layout, vec![uniform.as_entire_binding(),
            wgpu::BindingResource::TextureView(&c), wgpu::BindingResource::TextureView(&b[2]), wgpu::BindingResource::TextureView(&g[i]), wgpu::BindingResource::TextureView(&r[i])]));
        let resolve_filtered = std::array::from_fn(|i| bind(device, &pipelines.resolve_layout, vec![uniform.as_entire_binding(),
            wgpu::BindingResource::TextureView(&f[1]), wgpu::BindingResource::TextureView(&b[2]), wgpu::BindingResource::TextureView(&g[i]), wgpu::BindingResource::TextureView(&r[i])]));
        Self { _history: history, _guides: guides, _reflection: reflection, _composite: composite_image, _filtered: filtered, _bloom: bloom,
            trace, background_downsample, background_h, background_v, composite, denoise_first, denoise_second, extract, extract_filtered, horizontal, vertical, resolve, resolve_filtered, size, half }
    }
}
fn compute(encoder: &mut wgpu::CommandEncoder, pipeline: &wgpu::ComputePipeline, group: &wgpu::BindGroup, size: (u32, u32)) {
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("raytrace-compute"), timestamp_writes: None });
    pass.set_pipeline(pipeline); pass.set_bind_group(0, group, &[]);
    pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert!(frame_size(3840, 2160, &options, &large).is_ok());
        assert!(frame_size(5120, 2880, &options, &large).is_err());
        let half = RenderOptions { render_scale: 0.5, ..options };
        assert_eq!(frame_size(1280, 800, &half, &large).unwrap(), (640, 400));
    }
}
