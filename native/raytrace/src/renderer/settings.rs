//! Settings ownership and sparse inheritance; GPU resources remain with Renderer.
use super::{RenderOptions, Renderer, record_error};
use crate::{
    antialias::AntiAliasing,
    appearance::{self, SettingsSnapshot, UiOverrides, UI_TARGETS},
    control_spec,
    panel::{Control, PanelEdit, PanelValues},
    scene::SceneParameters,
    ui_material::{UiLight, UiLightSpans},
};
use std::borrow::Cow;

fn admitted_ui_lights(enabled: bool, lights: &[UiLight]) -> &[UiLight] {
    if enabled { lights } else { &[] }
}

pub(super) fn light_snapshot_matches(lights: &[UiLight], attenuations: &[f32],
    previous_lights: &[UiLight], previous_attenuations: &[f32]) -> bool {
    lights == previous_lights && attenuations == previous_attenuations
}

#[derive(Clone, Copy, PartialEq)]
struct LightGain { power: f32, color: [f32; 3], attenuation: f32 }
impl LightGain {
    const IDENTITY: Self = Self { power: 1.0, color: [1.0; 3], attenuation: 0.0 };

    fn from_values(values: &PanelValues) -> Self {
        Self { power: values.ui_brightness * values.light_exposure.exp2(),
            color: values.ui_color.map(pion_ui::color::srgb_to_linear), attenuation: values.light_attenuation }
    }

    fn affects_radiance(self) -> bool {
        self.power != Self::IDENTITY.power || self.color != Self::IDENTITY.color
    }
}

// Kept only once the corresponding effective ordered source list is accepted.
// Settings edits invalidate it; layout updates reuse the resolved gains.
pub(super) struct LightGains { global: LightGain, instances: Vec<(u64, LightGain)> }
impl LightGains {
    fn new(global: &PanelValues, overrides: &UiOverrides) -> Self {
        let gain = LightGain::from_values(global);
        let instances = UI_TARGETS.iter().skip(1).filter_map(|&(id, _)| {
            let local = LightGain::from_values(&overrides.resolve(id, global));
            (local != gain).then_some((id, local))
        }).collect();
        Self { global: gain, instances }
    }

    fn get_gain(&self, id: u64) -> LightGain {
        let id = appearance::message_strip_target(id).unwrap_or(id);
        self.instances.iter().find(|&&(target, _)| target == id)
            .map_or(self.global, |&(_, gain)| gain)
    }

    fn attenuations(&self, lights: &[UiLight]) -> Vec<f32> {
        lights.iter().map(|light| self.get_gain(light.id).attenuation).collect()
    }

    fn effective<'a>(&self, lights: &'a [UiLight]) -> Result<Cow<'a, [UiLight]>, String> {
        if !self.global.affects_radiance() && lights.iter().all(|l| !self.get_gain(l.id).affects_radiance()) {
            // The inner setter validates and packs these unchanged producer values.
            return Ok(Cow::Borrowed(lights));
        }
        lights.iter().map(|&raw| {
            let gain = self.get_gain(raw.id);
            let mut light = raw;
            if gain.affects_radiance() {
                // Validate the producer independently: a gain may mask an invalid value.
                raw.gpu()?;
                light.power *= gain.power;
                for c in 0..3 { light.color[c] *= gain.color[c]; }
            }
            Ok(light)
        }).collect::<Result<Vec<_>, _>>().map(Cow::Owned)
    }
}

// Only the Composer has the complete preset. Oneiron 3003 shares the
// Frost default, keeping its other material fields and explicit overrides.
fn resolve_element_values(oneiron_ui: bool, id: u64, global: &PanelValues, overrides: &UiOverrides) -> PanelValues {
    let mut values = if id == 0 { *global } else { overrides.resolve(id, global) };
    if oneiron_ui && matches!(id, 0 | 3000 | 3003) {
        let authored = global.override_mask | values.override_mask;
        for (c, fallback) in Control::THEMED_GLASS {
            if (id != 3003 || c == Control::BackgroundBlur) && authored & c.bit() == 0 {
                values.set_appearance(c, fallback);
            }
        }
    }
    values
}

fn is_render_option(control: Control) -> bool {
    matches!(control, Control::UiLights | Control::GlassReflections)
}

fn apply_render_switch(options: &mut RenderOptions, edit: PanelEdit) -> Result<bool, String> {
    let flag = match edit.control {
        Control::UiLights => &mut options.ui_lights,
        Control::GlassReflections => &mut options.glass_reflections,
        _ => return Ok(false),
    };
    validate_global(edit)?;
    *flag = edit.value == 1.0;
    Ok(true)
}

fn restore_global_options(mut options: RenderOptions, edits: &[PanelEdit]) -> Result<(RenderOptions, u64), String> {
    let mut keys = std::collections::HashSet::new();
    let mut authored = 0;
    for &edit in edits {
        if edit.inherit || !appearance::supported(0, edit.control) || !keys.insert(edit.control.key()) {
            return Err("invalid global settings entry".into());
        }
        if !apply_render_switch(&mut options, edit)? {
            validate_global(edit)?;
        }
        if is_render_option(edit.control) { authored |= edit.control.bit(); }
    }
    Ok((options, authored))
}

impl RenderOptions {
    /// Apply saved switches before GPU allocation; missing keys keep launch defaults.
    pub fn with_saved_render_options(self, settings: &SettingsSnapshot) -> Result<Self, String> {
        restore_global_options(self, &settings.globals).map(|(options, _)| options)
    }
}

fn global_settings_edits(values: &PanelValues) -> Vec<PanelEdit> {
    // The typed snapshot retains retired background values for legacy callers.
    // GPUI preserves their on-disk keys and values separately from live edits.
    // An explicit key is authoritative, even at its default or zero. Leave
    // untouched options sparse, since an absent key follows this host's defaults.
    appearance::persistent_controls().iter().copied()
        .filter(|&c| !(c.has_sparse_default() || is_render_option(c) || c == Control::BlurQuality) || values.has_override(c))
        .map(|c| c.ramp_target().map_or_else(|| PanelEdit::scalar(c, values.get(c)), |r| PanelEdit::ramp(c, *values.ramps.get(r))))
        .collect()
}

fn apply_global_appearance_edit(global: &mut PanelValues, edit: PanelEdit) -> Result<(), String> {
    let c = edit.control;
    let value = if edit.inherit {
        if !c.has_sparse_default() || edit != PanelEdit::inherit(c) { return Err("invalid global rollback".into()); }
        global.override_mask &= !c.bit();
        PanelValues::default().get(c)
    } else {
        validate_global(edit)?;
        if c.has_sparse_default() { global.override_mask |= c.bit(); }
        edit.value
    };
    global.set_appearance(c, value);
    Ok(())
}

fn apply_blur_quality(quality: &mut u32, mask: &mut u64, edit: PanelEdit) -> Result<bool, String> {
    let c = Control::BlurQuality;
    let before = *quality;
    if edit.inherit {
        if edit != PanelEdit::inherit(c) { return Err("invalid quality rollback".into()); }
        *quality = PanelValues::BLUR_QUALITY_DEFAULT;
        *mask &= !c.bit();
    } else {
        validate_global(edit)?;
        *quality = edit.value as u32;
        *mask |= c.bit();
    }
    Ok(before != *quality)
}

fn apply_override_edit(overrides: &mut UiOverrides, id: u64, edit: PanelEdit) -> Result<bool, String> {
    let c = edit.control;
    if c == Control::Defaults {
        if edit.ramp.is_some() || edit.inherit || !edit.value.is_finite() { return Err("invalid defaults action".into()); }
        Ok(overrides.clear_target(id))
    } else if !appearance::supported(id, c) || edit.ramp.is_some() { Err("unsupported instance parameter".into()) }
    else if edit.inherit { Ok(overrides.clear(id, c)) }
    else { overrides.set(id, c, edit.value) }
}

impl Renderer {
    fn global_panel_values(&self, paused: bool) -> PanelValues {
        PanelValues { ramps: crate::ramps::RampSet { scene: self.scene.ramps }, paused, glass: self.glass,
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
    pub fn apply_panel_edit(&mut self, edit: PanelEdit) -> Result<(), String> {
        if self.apply_instance_edit(edit)? { return Ok(()); }
        let mut options = self.options;
        if apply_render_switch(&mut options, edit)? {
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
        let defaults = PanelValues::default();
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

    pub(super) fn set_live_options(&mut self, next: RenderOptions) -> Result<(), String> {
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
            if let Some(layer) = &mut frame.layered { layer.invalidate_optics(); }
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

    /// Geometry and sparse appearance visibility only. The material stays entirely on the GPU.
    pub fn oneiron_composer_active(&self) -> bool {
        self.oneiron_ui && self.composer_visible && self.glass_surface.is_some() && self.element_values(3000).glass
    }

    pub fn selected_target(&self) -> u64 { UI_TARGETS[self.target_index as usize].0 }
    pub fn panel_values(&self, paused: bool) -> PanelValues {
        self.resolved_values(self.selected_target(), paused)
    }
    pub(super) fn element_values(&self, id: u64) -> PanelValues {
        self.resolved_values(id, false)
    }
    fn resolved_values(&self, id: u64, paused: bool) -> PanelValues {
        resolve_element_values(self.oneiron_ui, id, &self.global_panel_values(paused), &self.overrides)
    }
    pub fn settings_snapshot(&self, paused: bool) -> SettingsSnapshot {
        SettingsSnapshot {
            globals: global_settings_edits(&self.global_panel_values(paused)),
            instances: self.overrides.entries(),
        }
    }
    /// The graph was seeded from saved render options; Defaults still follows the launch choice.
    pub fn restore_startup_settings(&mut self, settings: &SettingsSnapshot, launch: RenderOptions) -> Result<(), String> {
        launch.validate()?;
        self.startup_options = launch;
        self.restore_settings(settings)
    }

    pub fn restore_settings(&mut self, settings: &SettingsSnapshot) -> Result<(),String> {
        let mut overrides = UiOverrides::default();
        let (options, option_mask) = restore_global_options(self.startup_options, &settings.globals)?;
        let mut targets = std::collections::HashSet::new();
        for (id, edits) in &settings.instances {
            if !targets.insert(*id) { return Err("duplicate instance settings".into()); }
            let mut fields = std::collections::HashSet::new();
            for edit in edits {
                if edit.inherit || edit.ramp.is_some() || !fields.insert(edit.control.key()) { return Err("invalid instance settings entry".into()); }
                overrides.set(*id,edit.control,edit.value)?;
            }
        }
        // Admit and commit the final recipe together, including when a saved
        // reflection setting and Post mode both differ from startup.
        self.set_live_options(options)?;
        let target = std::mem::replace(&mut self.target_index, 0);
        self.overrides = overrides;
        let restored: Result<(), String> = (|| {
            self.reset_global_appearance()?;
            self.global_appearance_mask |= option_mask;
            for edit in settings.globals.iter().copied().filter(|e| !is_render_option(e.control)) {
                self.apply_panel_edit(edit)?;
            }
            Ok(())
        })();
        self.target_index = target;
        restored?;
        self.sync_appearances()
    }
    fn apply_instance_edit(&mut self, edit: PanelEdit) -> Result<bool,String> {
        let c = edit.control;
        if c == Control::Target {
            if edit.ramp.is_some() || edit.inherit || !edit.value.is_finite() || edit.value.fract()!=0.0 || edit.value<0.0 || edit.value as usize>=UI_TARGETS.len() { return Err("invalid settings target".into()); }
            self.target_index = edit.value as u32; return Ok(true);
        }
        let id = self.selected_target();
        if id != 0 {
            let before = self.element_values(id);
            if apply_override_edit(&mut self.overrides, id, edit)? {
                let after = self.element_values(id);
                self.invalidate_appearance(id, appearance::persistent_controls().iter().copied()
                    .filter(|&field| before.get(field) != after.get(field)))?;
            }
            return Ok(true);
        }
        if c == Control::BlurQuality {
            if apply_blur_quality(&mut self.blur_quality, &mut self.global_appearance_mask, edit)? {
                if let Some(optics) = &mut self.optics { optics.frame.lens_valid = false; }
            }
            self.check_error()?;
            return Ok(true);
        }
        if !appearance::supported(3001, c) {
            if edit.inherit { return Err("global defaults have no parent override".into()); }
            return Ok(false);
        }
        let before = self.global_panel_values(false);
        let mut after = before;
        apply_global_appearance_edit(&mut after, edit)?;
        if before.get(c) == after.get(c) && before.override_mask == after.override_mask { return Ok(true); }
        self.set_global_appearance(&after);
        // A source-only edit belongs to the snapshot even when every receiver
        // is masked or already displays this value. Chat uses raw globals.
        let visible_change = is_lamp_control(c)
            || (self.chat_glass.count() != 0 && (before.glass || after.glass) && before.get(c) != after.get(c))
            || (3000..=3003).any(|id| resolve_element_values(self.oneiron_ui, id, &before, &self.overrides).get(c)
                != resolve_element_values(self.oneiron_ui, id, &after, &self.overrides).get(c));
        if visible_change { self.invalidate_appearance(0, [c].into_iter())?; }
        Ok(true)
    }
    fn set_global_appearance(&mut self, v: &PanelValues) {
        self.global_appearance_mask = v.override_mask;
        self.glass = v.glass;
        self.glass_edge_width = v.glass_edge_width;
        self.glass_color = v.glass_color;
        self.glass_opacity = v.glass_opacity;
        self.reflection_strength = v.reflection_strength;
        self.glass_roughness = v.reflection_roughness;
        self.background_blur = v.background_blur;
        self.glass_dispersion = v.glass_dispersion;
        self.blur_quality = v.blur_quality;
        self.glass_brightness = v.glass_brightness;
        self.ui_color = v.ui_color;
        self.ui_brightness = v.ui_brightness;
        self.light_exposure = v.light_exposure;
        self.light_attenuation = v.light_attenuation;
        self.reflection_exposure = v.reflection_exposure;
        self.reflection_attenuation = v.reflection_attenuation;
    }
    fn invalidate_appearance(&mut self, id: u64, changed: impl Iterator<Item = Control>) -> Result<(), String> {
        let mut sync = false;
        for c in changed {
            if is_coating_control(c) {
                self.display_dirty = true;
            } else if matches!(c, Control::BackgroundBlur | Control::GlassBrightness | Control::GlassDispersion
                | Control::ReflectionExposure | Control::ReflectionAttenuation) {
                // Recompute optical output without changing lamps or their gain cache.
                if let Some(optics) = &mut self.optics { optics.frame.lens_valid = false; }
            } else if is_lamp_control(c) {
                self.ui_light_gains = None;
                sync |= id == 0 || id == 3001;
            } else {
                sync = true; // bevel, reflection material or visibility
            }
        }
        if sync {
            self.ui_dirty = true;
            self.sync_appearances()?;
        } else {
            self.reapply_ui_lights()?;
        }
        self.check_error()
    }
    pub(super) fn sync_appearances(&mut self) -> Result<(),String> {
        let values = std::array::from_fn(|slot| {
            let v = self.element_values(3000 + slot as u64);
            (v.glass_edge_width, v.reflection_roughness, v.reflection_strength)
        });
        self.scene.set_ui_appearances(values, |geometry, material| {
            self.geometry_dirty |= geometry;
            self.materials_dirty |= material;
            self.ui_dirty |= geometry || material;
        })?;
        let raw = self.ui_material_input;
        self.set_ui_materials(raw)?;
        self.reapply_ui_lights()
    }
    pub fn set_ui_materials(&mut self, mut snapshot: crate::ui_material::UiMaterialSnapshot) -> Result<(),String> {
        // The attachment Cross is stored separately from the ordered lamp list.
        if !self.options.ui_lights { snapshot.emission = None; }
        snapshot.validate()?;
        let mut effective = snapshot;
        if let Some(emission) = &mut effective.emission {
            emission.power *= LightGain::from_values(&self.element_values(3001)).power;
        }
        let color = self.element_values(3001).ui_color;
        if color != self.ui_material_color {
            self.ui_material_color = color;
            self.ui_dirty = true;
        }
        self.set_ui_materials_inner(effective)?;
        self.ui_material_input = snapshot;
        Ok(())
    }
    /// Validate and replace the admitted layout-owned lamps, preserving source order.
    pub fn set_ui_lights(&mut self, lights: &[UiLight]) -> Result<bool,String> {
        // Store only admitted lamps so F12 reapply also uses the empty list when disabled.
        let lights = admitted_ui_lights(self.options.ui_lights, lights);
        if self.ui_light_gains.is_some() && lights == self.ui_lights_input {
            self.check_error()?;
            return Ok(false);
        }
        let changed = self.apply_ui_lights(lights)?;
        self.ui_lights_input.clear();
        self.ui_lights_input.extend_from_slice(lights);
        Ok(changed)
    }

    fn apply_ui_lights(&mut self, lights: &[UiLight]) -> Result<bool,String> {
        let new_gains = self.ui_light_gains.is_none().then(|| LightGains::new(&self.global_panel_values(false), &self.overrides));
        let gains = self.ui_light_gains.as_ref().or(new_gains.as_ref()).unwrap();
        let effective = gains.effective(lights)?;
        let attenuations = gains.attenuations(lights);
        let changed = self.set_ui_lights_inner(&effective, &attenuations)?;
        if let Some(gains) = new_gains { self.ui_light_gains = Some(gains); }
        Ok(changed)
    }

    pub(super) fn reapply_ui_lights(&mut self) -> Result<(),String> {
        if self.ui_light_gains.is_some() { return Ok(()); }
        let lights = std::mem::take(&mut self.ui_lights_input);
        let result = self.apply_ui_lights(&lights);
        self.ui_lights_input = lights;
        result.map(|_| ())
    }
}
fn is_lamp_control(control: Control) -> bool {
    matches!(control, Control::UiBrightness | Control::UiRed | Control::UiGreen | Control::UiBlue
        | Control::LightExposure | Control::LightAttenuation)
}
fn is_coating_control(control: Control) -> bool {
    matches!(control, Control::GlassRed | Control::GlassGreen | Control::GlassBlue | Control::Opacity)
}

fn validate_global(edit: PanelEdit) -> Result<(),String> {
    use Control::*;
    if edit.control.ramp_target().is_some() { return if edit.ramp.is_some_and(|r|r.validate()) {Ok(())} else {Err("invalid saved ramp".into())}; }
    if edit.inherit || edit.ramp.is_some() || !edit.value.is_finite() { return Err("invalid scalar setting".into()); }
    let x=edit.value;
    let valid = match edit.control {
        Paused|AntiAlias|Glass|UiLights|GlassReflections => x==0.0||x==1.0,
        CurveBrightness => (0.0..=4.0).contains(&x),
        CurveWidth|ParticleSize => (0.25..=4.0).contains(&x),
        CurveSaturation|ParticleSaturation => (0.0..=2.0).contains(&x),
        ParticleBrightness => (0.0..=6.0).contains(&x),
        _ => control_spec::accepts_continuous(edit.control, x),
    };
    if valid {Ok(())} else {Err(format!("invalid saved {}",edit.control.key()))}
}

#[cfg(test)]
mod tests;
