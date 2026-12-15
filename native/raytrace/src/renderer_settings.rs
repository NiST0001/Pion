//! Settings ownership and sparse inheritance; GPU resources remain with Renderer.
use super::*;
use crate::{appearance::{self, SettingsSnapshot, UiOverrides, UI_TARGETS}, control_spec, panel::{Control, PanelEdit, PanelValues}, ui_material::UiLight};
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

pub(super) fn apply_render_switch(options: &mut RenderOptions, edit: PanelEdit) -> Result<bool, String> {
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
    pub(super) fn apply_instance_edit(&mut self, edit: PanelEdit) -> Result<bool,String> {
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
    pub(super) fn set_global_appearance(&mut self, v: &PanelValues) {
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

pub(super) fn validate_global(edit: PanelEdit) -> Result<(),String> {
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
mod tests {
    use super::*;

    #[test]
    fn reflection_controls_inherit_defaults_and_leave_source_gains_unchanged() {
        let mut global = PanelValues::default();
        let mut overrides = UiOverrides::default();
        let gain = LightGain::from_values(&global);
        for c in [Control::ReflectionExposure, Control::ReflectionAttenuation] {
            assert!(!global_settings_edits(&global).iter().any(|e| e.control == c));
            apply_global_appearance_edit(&mut global, PanelEdit::scalar(c, -50.0)).unwrap();
            apply_override_edit(&mut overrides, 3000, PanelEdit::scalar(c, 0.0)).unwrap();
            for id in 3000..=3003 {
                assert_eq!(resolve_element_values(true, id, &global, &overrides).get(c),
                    if id == 3000 { 0.0 } else { -50.0 });
            }
            assert_eq!(resolve_element_values(true, 0, &global, &overrides).get(c), -50.0);
            apply_override_edit(&mut overrides, 3000, PanelEdit::inherit(c)).unwrap();
            assert_eq!(resolve_element_values(true, 3000, &global, &overrides).get(c), -50.0);
            apply_global_appearance_edit(&mut global, PanelEdit::scalar(c, 0.0)).unwrap();
            assert!(global_settings_edits(&global).contains(&PanelEdit::scalar(c, 0.0)));
            apply_global_appearance_edit(&mut global, PanelEdit::inherit(c)).unwrap();
            assert!(!global_settings_edits(&global).iter().any(|e| e.control == c));
            assert_eq!(LightGain::from_values(&global) == gain, true);
        }
        assert!(global == PanelValues::default());
    }

    #[test]
    fn blur_quality_preserves_sparse_explicit_default_and_rejects_fractions() {
        let c = Control::BlurQuality;
        let mut values = PanelValues::default();
        assert!(!global_settings_edits(&values).iter().any(|e| e.control == c));
        for invalid in [0.0, 4.0, 1.5, 2.0001, f32::NAN, f32::INFINITY] {
            let before = values;
            assert!(apply_blur_quality(&mut values.blur_quality, &mut values.override_mask, PanelEdit::scalar(c, invalid)).is_err());
            assert_eq!(values, before);
        }
        for quality in [3.0, 1.0, 2.0] {
            apply_blur_quality(&mut values.blur_quality, &mut values.override_mask, PanelEdit::scalar(c, quality)).unwrap();
            assert!(global_settings_edits(&values).contains(&PanelEdit::scalar(c, quality)));
        }
        assert!(apply_blur_quality(&mut values.blur_quality, &mut values.override_mask, PanelEdit::inherit(c)).unwrap());
        assert_eq!(values.blur_quality, 3);
        assert!(!global_settings_edits(&values).iter().any(|e| e.control == c));
        assert_eq!(values, PanelValues::default());
    }

    #[test]
    fn dispersion_keeps_zero_override_and_independent_defaults() {
        let c = Control::GlassDispersion;
        let mut global = PanelValues::default();
        let mut overrides = UiOverrides::default();
        for invalid in [f32::NEG_INFINITY, f32::INFINITY, f32::NAN] {
            assert!(apply_global_appearance_edit(&mut global, PanelEdit::scalar(c, invalid)).is_err());
            assert!(apply_override_edit(&mut overrides, 3000, PanelEdit::scalar(c, invalid)).is_err());
        }
        apply_global_appearance_edit(&mut global, PanelEdit::scalar(c, 0.75)).unwrap();
        apply_override_edit(&mut overrides, 3000, PanelEdit::scalar(c, 0.0)).unwrap();
        assert_eq!(overrides.entries(), [(3000, vec![PanelEdit::scalar(c, 0.0)])]);
        let resolve = |id, g: &PanelValues, o: &UiOverrides| resolve_element_values(true, id, g, o).get(c);
        assert_eq!(resolve(3000, &global, &overrides), 0.0);
        assert_eq!(resolve(3002, &global, &overrides), 0.75);
        // Global Defaults retains the local zero, and deletes the authored global key.
        global = PanelValues::default();
        assert!(global_settings_edits(&global).iter().all(|e| e.control != c));
        assert_eq!(resolve(3000, &global, &overrides), 0.0);
        apply_override_edit(&mut overrides, 3000, PanelEdit::inherit(c)).unwrap();
        assert_eq!(resolve(3000, &global, &overrides), PanelValues::GLASS_DISPERSION_DEFAULT);
    }

    #[test]
    fn composer_glass_visibility_respects_sparse_override() {
        let mut global = PanelValues::default();
        global.glass = true;
        let mut overrides = UiOverrides::default();
        overrides.set(3000, Control::Glass, 0.0).unwrap();
        assert!(!resolve_element_values(true, 3000, &global, &overrides).glass);
        assert!(resolve_element_values(true, 3001, &global, &overrides).glass);
    }

    #[test]
    fn oneiron_materials_are_ephemeral_targeted_and_sparse() {
        let mut global = PanelValues::default();
        global.glass = false;
        global.glass_color = [0.7, 0.6, 0.5];
        let mut overrides = UiOverrides::default();
        let resolve = |id, overrides: &UiOverrides| resolve_element_values(true, id, &global, overrides);
        let preset = resolve(3000, &overrides);
        assert!(!preset.glass);
        assert_eq!(preset.override_mask, 0);
        assert_eq!(preset.glass_color, [0.18, 0.17, 0.155]);
        assert_eq!(preset.glass_opacity, global.glass_opacity);
        assert_eq!(preset.background_blur, 0.40);
        assert_eq!(preset.reflection_strength, global.reflection_strength);
        assert_eq!(preset.reflection_roughness, global.reflection_roughness);
        assert_eq!(preset.glass_brightness, global.glass_brightness);
        assert_eq!(preset.glass_edge_width, global.glass_edge_width);
        assert!(overrides.entries().is_empty());
        for &(id, _) in UI_TARGETS {
            for &control in appearance::persistent_controls() {
                let inherited = overrides.resolve(id, &global).get(control);
                assert_eq!(resolve_element_values(false, id, &global, &overrides).get(control), inherited);
                let expected = if matches!(id, 0 | 3000) || (id == 3003 && control == Control::BackgroundBlur) {
                    preset.get(control)
                } else { inherited };
                assert_eq!(resolve(id, &overrides).get(control), expected);
            }
        }
        overrides.set(3000, Control::GlassRed, 0.8).unwrap();
        overrides.set(3000, Control::BackgroundBlur, 0.0).unwrap();
        overrides.set(3000, Control::Glass, 1.0).unwrap();
        let explicit = resolve(3000, &overrides);
        assert_eq!(explicit.glass_color, [0.8, 0.17, 0.155]);
        assert_eq!(explicit.background_blur, 0.0);
        assert!(explicit.glass);
        assert_ne!(explicit.override_mask & (1u64 << Control::GlassRed as u32), 0);
        assert!(overrides.clear(3000, Control::GlassRed));
        assert_eq!(resolve(3000, &overrides).glass_color, preset.glass_color);
        assert!(overrides.clear_target(3000));
        for &control in appearance::persistent_controls() {
            assert_eq!(resolve(3000, &overrides).get(control), preset.get(control));
        }
        overrides.set(3002, Control::GlassGreen, 0.4).unwrap();
        overrides.set(3002, Control::Opacity, 0.1).unwrap();
        overrides.set(3002, Control::BackgroundBlur, 0.0).unwrap();
        overrides.set(3002, Control::Glass, 1.0).unwrap();
        let explicit_sidebar = resolve(3002, &overrides);
        assert_eq!(explicit_sidebar.glass_color, [0.7, 0.4, 0.5]);
        assert_eq!(explicit_sidebar.glass_opacity, 0.1);
        assert_eq!(explicit_sidebar.background_blur, 0.0);
        assert!(explicit_sidebar.glass);
        assert_ne!(explicit_sidebar.override_mask & (1u64 << Control::GlassGreen as u32), 0);
        // Explicit edits retain their priority when leaving Oneiron too.
        let ordinary_sidebar = resolve_element_values(false, 3002, &global, &overrides);
        assert_eq!(ordinary_sidebar.glass_color, [0.7, 0.4, 0.5]);
        assert_eq!(ordinary_sidebar.background_blur, 0.0);
        assert!(overrides.clear(3002, Control::BackgroundBlur));
        assert_eq!(resolve(3002, &overrides).background_blur, global.background_blur);
        assert!(overrides.clear_target(3002));
        for &control in appearance::persistent_controls() {
            assert_eq!(resolve(3002, &overrides).get(control), global.get(control));
        }
        assert_eq!(global.glass_color, [0.7, 0.6, 0.5]);
        assert!(overrides.entries().is_empty());
    }

    #[test]
    fn oneiron_topbar_blur_preserves_explicit_zero_and_inheritance() {
        let blur = Control::BackgroundBlur;
        let mut global = PanelValues::default();
        let mut overrides = UiOverrides::default();
        let resolve = |global: &PanelValues, overrides: &UiOverrides| {
            resolve_element_values(true, 3003, global, overrides).background_blur
        };
        assert_eq!(resolve(&global, &overrides), 0.40);
        apply_global_appearance_edit(&mut global, PanelEdit::scalar(blur, 0.0)).unwrap();
        assert_eq!(resolve(&global, &overrides), 0.0);
        overrides.set(3003, blur, 0.23).unwrap();
        assert_eq!(resolve(&global, &overrides), 0.23);
        apply_global_appearance_edit(&mut global, PanelEdit::inherit(blur)).unwrap();
        overrides.set(3003, blur, 0.0).unwrap();
        assert_eq!(resolve(&global, &overrides), 0.0);
        assert!(overrides.clear(3003, blur));
        assert_eq!(resolve(&global, &overrides), 0.40);
    }

    #[test]
    fn panel_restore_inheritance_follows_all_composer_globals() {
        use Control::*;
        let mut global = PanelValues::default();
        let mut overrides = UiOverrides::default();
        let fields = appearance::persistent_controls().iter().copied().filter(|&c| appearance::supported(3000, c));
        for c in fields.clone() {
            let local = if c == EdgeWidth { 0.02 } else { 0.0 };
            apply_override_edit(&mut overrides, 3000, PanelEdit::scalar(c, local)).unwrap();
        }
        apply_global_appearance_edit(&mut global, PanelEdit::scalar(Opacity, 0.75)).unwrap();
        let resolve = |id, global: &PanelValues, overrides: &UiOverrides| resolve_element_values(true, id, global, overrides);
        assert_eq!(resolve(3000, &global, &overrides).glass_opacity, 0.0);
        apply_override_edit(&mut overrides, 3000, PanelEdit::inherit(Opacity)).unwrap();
        let local = resolve(3000, &global, &overrides);
        assert_eq!(local.glass_opacity, 0.75);
        assert!(fields.clone().all(|c| local.has_override(c) == (c != Opacity)));

        apply_override_edit(&mut overrides, 3000, PanelEdit::scalar(Defaults, 0.)).unwrap();
        assert!(overrides.entries().is_empty());
        for c in fields {
            assert_eq!(resolve(3000, &global, &overrides).get(c), resolve(0, &global, &overrides).get(c));
            let value = match c { Glass => 0.0, EdgeWidth => 0.03, _ => 0.25 };
            apply_global_appearance_edit(&mut global, PanelEdit::scalar(c, value)).unwrap();
            assert_eq!(resolve(3000, &global, &overrides).get(c), value, "{c:?}");
        }
    }

    #[test]
    fn typed_snapshot_keeps_legacy_defaults_and_authored_values() {
        use Control::*;
        let mut values = PanelValues::default();
        let legacy_edits = |v: &PanelValues| global_settings_edits(v).into_iter()
            .filter(|e| e.control.is_legacy_background()).collect::<Vec<_>>();
        let defaults = legacy_edits(&values);
        assert_eq!(defaults.len(), 12);
        assert!(defaults.contains(&PanelEdit::scalar(CurveWidth, 1.0)));
        assert!(defaults.contains(&PanelEdit::ramp(ParticleSizeRamp, pion_ui::ScalarRamp::linear())));
        let ramp = pion_ui::ScalarRamp::flat(0.27);
        values.ramps.set(CurveBrightnessRamp.ramp_target().unwrap(), ramp);
        values.particle_brightness = 2.4;
        let authored = legacy_edits(&values);
        assert!(authored.contains(&PanelEdit::ramp(CurveBrightnessRamp, ramp)));
        assert!(authored.contains(&PanelEdit::scalar(ParticleBrightness, 2.4)));
        for edit in &authored { assert!(validate_global(*edit).is_ok()); }
        apply_global_appearance_edit(&mut values, PanelEdit::scalar(Opacity, 0.42)).unwrap();
        assert_eq!(legacy_edits(&values), authored);
    }

    #[test]
    fn sparse_global_snapshot_preserves_missing_zero_and_equal_values() {
        let overrides = UiOverrides::default();
        let unrelated = PanelValues { exposure: -1.0, ..PanelValues::default() };
        let preset = resolve_element_values(true, 0, &unrelated, &overrides);
        let saved = global_settings_edits(&unrelated);
        assert!(saved.contains(&PanelEdit::scalar(Control::Exposure, -1.0)));
        assert!(saved.iter().all(|e| !e.control.has_sparse_default()));
        for &c in appearance::persistent_controls().iter().filter(|c| c.has_sparse_default()) {
            for value in [0.0, 0.25, unrelated.get(c), preset.get(c)] {
                let mut global = unrelated;
                let edit = PanelEdit::scalar(c, value);
                apply_global_appearance_edit(&mut global, edit).unwrap();
                let saved = global_settings_edits(&global);
                assert_eq!(saved.iter().copied().filter(|e| e.control.has_sparse_default()).collect::<Vec<_>>(), [edit]);
                let mut restored = PanelValues::default();
                for e in saved.into_iter().filter(|e| appearance::supported(3001, e.control)) {
                    apply_global_appearance_edit(&mut restored, e).unwrap();
                }
                for id in [0, 3000, 3001] {
                    let readout = resolve_element_values(true, id, &restored, &overrides);
                    assert_eq!(readout.get(c), value);
                    assert_eq!(readout.override_mask, if id == 0 { c.bit() } else { 0 });
                }
                apply_global_appearance_edit(&mut global, PanelEdit::inherit(c)).unwrap();
                assert_eq!(global, unrelated);
            }
        }
    }

    #[test]
    fn render_switches_restore_independently_and_preserve_explicit_zero() {
        use Control::*;
        let defaults = RenderOptions::default();
        let gpui = RenderOptions { render_scale: 0.75, ui_lights: false, glass_reflections: false };
        for startup in [defaults, gpui] {
            let exposure = PanelEdit::scalar(Exposure, 1.0);
            let (options, authored) = restore_global_options(startup, &[exposure]).unwrap();
            assert_eq!((options.ui_lights, options.glass_reflections, authored),
                (startup.ui_lights, startup.glass_reflections, 0));
            let edit = PanelEdit::scalar(UiLights, 0.0);
            let (options, authored) = restore_global_options(startup, &[exposure, edit]).unwrap();
            assert!(!options.ui_lights);
            assert_eq!(options.glass_reflections, startup.glass_reflections);
            assert_eq!(options.render_scale, startup.render_scale);
            let values = PanelValues { ui_lights: options.ui_lights, glass_reflections: options.glass_reflections,
                override_mask: authored, ..PanelValues::default() };
            let saved = global_settings_edits(&values);
            assert_eq!(saved.into_iter().filter(|e| is_render_option(e.control)).collect::<Vec<_>>(), [edit]);
        }
        let (mut options, _) = restore_global_options(gpui, &[PanelEdit::scalar(GlassReflections, 1.0)]).unwrap();
        assert!(options.glass_reflections && !options.ui_lights);
        for invalid in [PanelEdit::scalar(GlassReflections, 0.5), PanelEdit::inherit(GlassReflections)] {
            assert!(apply_render_switch(&mut options, invalid).is_err());
            assert!(options.glass_reflections && !options.ui_lights);
        }
        for control in [UiLights, GlassReflections] {
            assert!(apply_override_edit(&mut UiOverrides::default(), 3001, PanelEdit::scalar(control, 1.0)).is_err());
        }
    }

    #[test]
    fn ui_light_gate_discards_all_lamps_or_borrows_the_original_slice() {
        let tab = UiLight::topbar_tab(80.0, [10.0, 20.0], [160.0, 120.0], 40.0).unwrap();
        let ordered = [UiLight { id: 9_123, ..tab }, tab];
        let defaults = RenderOptions::default();
        assert!(std::ptr::eq(admitted_ui_lights(defaults.ui_lights, &ordered), &ordered[..]));
        assert!(admitted_ui_lights(false, &ordered).is_empty());
    }

    #[test]
    fn lamp_global_fields_keep_missing_and_zero_distinct_and_allow_rollback() {
        for c in [Control::LightExposure, Control::LightAttenuation] {
            let mut global = PanelValues::default();
            assert!(!global_settings_edits(&global).iter().any(|e| e.control == c));
            for value in [0.0, 1.0] {
                let edit = PanelEdit::scalar(c, value);
                apply_global_appearance_edit(&mut global, edit).unwrap();
                assert!(global.has_override(c));
                assert!(global_settings_edits(&global).contains(&edit));
                apply_global_appearance_edit(&mut global, PanelEdit::inherit(c)).unwrap();
                assert_eq!(global, PanelValues::default());
                assert!(!global_settings_edits(&global).iter().any(|e| e.control == c));
            }
        }
    }

    #[test]
    fn lamp_ev_and_attenuation_share_sparse_gain_resolution_and_upload_identity() {
        let mut global = PanelValues::default();
        global.ui_brightness = 0.5;
        global.light_exposure = 2.0;
        assert_eq!(LightGain::from_values(&global).power, 2.0);
        global.light_exposure = -2.0;
        assert_eq!(LightGain::from_values(&global).power, 0.125);
        let lamp = UiLight::topbar_tab(80.0, [10.0, 20.0], [160.0, 120.0], 40.0).unwrap();
        let lights = [UiLight { id: 9_123, ..lamp }, lamp];
        let mut overrides = UiOverrides::default();
        global.light_attenuation = 3.0;
        overrides.set(lamp.id, Control::LightAttenuation, 0.0).unwrap();
        let old = LightGains::new(&global, &overrides);
        let old_lights = old.effective(&lights).unwrap();
        let attenuation_only = LightGains::new(&PanelValues { ui_brightness: 1.0, light_attenuation: 3.0, ..Default::default() }, &overrides);
        assert!(matches!(attenuation_only.effective(&lights).unwrap(), Cow::Borrowed(_)));
        let old_attenuation = old.attenuations(&lights);
        assert_eq!(old_attenuation, [3.0, 0.0]);
        global.light_attenuation = 4.0;
        let next = LightGains::new(&global, &overrides);
        let next_lights = next.effective(&lights).unwrap();
        let next_attenuation = next.attenuations(&lights);
        assert_eq!(&*old_lights, &*next_lights);
        assert!(!light_snapshot_matches(&next_lights, &next_attenuation, &old_lights, &old_attenuation));
        assert!(light_snapshot_matches(&next_lights, &next_attenuation, &next_lights, &next_attenuation));
    }

    #[test]
    fn message_strips_share_only_their_role_and_allow_complete_recolouring() {
        use appearance::{ASSISTANT_STRIP, USER_STRIP};
        use Control::*;
        let global = PanelValues::default();
        let mut presets = UiOverrides::default();
        let face = crate::glass_surface::GlassSurface { x: 10., y: 10., width: 140., height: 80., corner_radius: 14.,
            viewport_width: 160., viewport_height: 120. };
        let lamps = [false, true, false].into_iter().enumerate()
            .map(|(i, user)| UiLight::message_strip(face, i, user)).collect::<Vec<_>>();
        let original = LightGains::new(&global, &presets).effective(&lamps).unwrap();
        assert_eq!(original[0].power, 0.8);
        assert_eq!(original[0].color, [1., 104. / 255., 31. / 255.].map(pion_ui::color::srgb_to_linear));
        assert_eq!(original[1].color, [149. / 255., 231. / 255., 1.].map(pion_ui::color::srgb_to_linear));
        for (c, x) in [(UiRed, 0.), (UiGreen, 0.), (UiBlue, 1.), (UiBrightness, 3.), (LightAttenuation, 2.)] {
            presets.set(ASSISTANT_STRIP, c, x).unwrap();
        }
        presets.set(USER_STRIP, UiBrightness, 0.).unwrap();
        let gains = LightGains::new(&global, &presets);
        let edited = gains.effective(&lamps).unwrap();
        assert_eq!(gains.attenuations(&lamps), [2., 0., 2.]);
        assert_ne!(edited[0].id, edited[2].id);
        for i in [0, 2] {
            assert_eq!(edited[i].color, [0., 0., 1.]);
            assert_eq!(edited[i].power, 1.2);
        }
        assert_eq!(edited[1].power, 0.);
        assert_eq!(edited[1].color, original[1].color);
        presets.clear_target(ASSISTANT_STRIP);
        assert_eq!(LightGains::new(&global, &presets).effective(&lamps).unwrap()[0], original[0]);
    }

    #[test]
    fn lamp_gains_preserve_order_inheritance_and_raw_validation() {
        let mut global = PanelValues { ui_brightness: 1.0, ..PanelValues::default() };
        let mut overrides = UiOverrides::default();
        let tab = UiLight::topbar_tab(80.0, [10.0, 20.0], [160.0, 120.0], 40.0).unwrap();
        let other = UiLight { id: 9_123, ..tab };
        let ordered = [other, tab];
        assert!(matches!(LightGains::new(&global, &overrides).effective(&ordered).unwrap(), Cow::Borrowed(_)));

        global.ui_brightness = 2.0;
        global.ui_color = [1.0, 0.5, 1.0];
        overrides.set(tab.id, Control::UiBrightness, 0.0).unwrap();
        let gains = LightGains::new(&global, &overrides);
        let effective = gains.effective(&ordered).unwrap();
        let green = tab.color[1] * pion_ui::color::srgb_to_linear(0.5);
        assert_eq!(&*effective, &[
            UiLight { power: other.power * 2.0, color: [other.color[0], green, other.color[2]], ..other },
            UiLight { power: 0.0, color: [tab.color[0], green, tab.color[2]], ..tab },
        ]);
        assert!(gains.effective(&[UiLight { power: 1e21, ..tab }]).is_err());

        assert!(overrides.clear_target(tab.id));
        let gains = LightGains::new(&global, &overrides);
        assert_eq!(gains.effective(&ordered).unwrap()[1].power, tab.power * 2.0);
    }

    #[test]
    fn saved_controls_preserve_finite_values_beyond_slider_bounds() {
        use Control::*;
        assert!(validate_global(PanelEdit::scalar(AntiAlias, 0.5)).is_err());
        let mut overrides = UiOverrides::default();
        let global = PanelValues::default();
        for (control, min, max, off_step, target) in [
            (AaStrength, 0.0, 1.0, 0.723, None),
            (AaThreshold, 0.01, 0.25, 0.0625, None),
            (AaRadius, 0.5, 2.0, 0.53, None),
            (Sharpen, 0.0, 10.0, 0.373, None),
            (EdgeWidth, 0.004, 0.070, 0.0203, Some(3000)),
            (ReflectionRoughness, 0.0, 0.35, 0.123, Some(3000)),
            (GlassDispersion, 0.0, 1.0, 0.123, Some(3000)),
            (UiBlue, 0.0, 1.0, 0.345, Some(100)),
        ] {
            let range = control_spec::slider_range(control).unwrap();
            assert_eq!((range.min, range.max), (min, max), "{control:?}");
            assert_ne!(range.constrain(off_step), Some(off_step), "{control:?}");
            for value in [min, max, off_step, max + 0.01] {
                assert!(validate_global(PanelEdit::scalar(control, value)).is_ok(), "{control:?}: {value}");
                if let Some(id) = target {
                    overrides.set(id, control, value).unwrap();
                    assert_eq!(overrides.resolve(id, &global).get(control).to_bits(), value.to_bits());
                }
            }
            for value in [f32::NAN, f32::INFINITY] {
                assert!(validate_global(PanelEdit::scalar(control, value)).is_err(), "{control:?}: {value}");
                if let Some(id) = target {
                    assert!(overrides.set(id, control, value).is_err(), "{control:?}: {value}");
                }
            }
        }
    }
}
