//! Settings ownership and sparse inheritance; GPU resources remain with Renderer.
use super::*;
use crate::{appearance::{self, SettingsSnapshot, UiOverrides, UI_TARGETS}, panel::{Control, PanelEdit, PanelValues}, ui_material::UiLight};
use std::borrow::Cow;

#[derive(Clone, Copy, PartialEq)]
struct LightGain { power: f32, color: [f32; 3] }
impl LightGain {
    const IDENTITY: Self = Self { power: 1.0, color: [1.0; 3] };

    fn from_values(values: &PanelValues) -> Self {
        Self { power: values.ui_brightness, color: values.ui_color.map(pion_ui::color::srgb_to_linear) }
    }
}

// Kept only once the corresponding effective ordered source list is accepted.
// Settings edits invalidate it; layout updates reuse the resolved gains.
pub(super) struct LightGains { global: LightGain, instances: Vec<(u64, LightGain)> }
impl LightGains {
    fn new(global: &PanelValues, overrides: &UiOverrides) -> Self {
        let gain = LightGain::from_values(global);
        let instances = if *overrides == UiOverrides::default() { Vec::new() } else {
            UI_TARGETS.iter().skip(1).filter_map(|&(id, _)| {
                let local = LightGain::from_values(&overrides.resolve(id, global));
                (local != gain).then_some((id, local))
            }).collect()
        };
        Self { global: gain, instances }
    }

    fn effective<'a>(&self, lights: &'a [UiLight]) -> Result<Cow<'a, [UiLight]>, String> {
        if self.global == LightGain::IDENTITY && self.instances.is_empty() {
            // The inner setter validates and packs these unchanged producer values.
            return Ok(Cow::Borrowed(lights));
        }
        lights.iter().map(|&raw| {
            let gain = self.instances.iter().find(|&&(id, _)| id == raw.id)
                .map_or(self.global, |&(_, gain)| gain);
            let mut light = raw;
            if gain != LightGain::IDENTITY {
                // Validate the producer independently: a gain may mask an invalid value.
                raw.gpu()?;
                light.power *= gain.power;
                for c in 0..3 { light.color[c] *= gain.color[c]; }
            }
            Ok(light)
        }).collect::<Result<Vec<_>, _>>().map(Cow::Owned)
    }
}

impl Renderer {
    pub fn selected_target(&self) -> u64 { UI_TARGETS[self.target_index as usize].0 }
    pub fn panel_values(&self, paused: bool) -> PanelValues {
        self.overrides.resolve(self.selected_target(), &self.global_panel_values(paused))
    }
    pub(super) fn element_values(&self, id: u64) -> PanelValues {
        self.overrides.resolve(id, &self.global_panel_values(false))
    }
    pub(super) fn enabled_glasses(&self) -> [bool;4] {
        std::array::from_fn(|slot| (slot != 0 || self.composer_visible) && self.element_values(3000+slot as u64).glass)
    }
    pub fn settings_snapshot(&self, paused: bool) -> SettingsSnapshot {
        let values = self.global_panel_values(paused);
        SettingsSnapshot { globals: appearance::persistent_controls().iter().map(|&c| {
            c.ramp_target().map_or_else(|| PanelEdit::scalar(c,values.get(c)), |r| PanelEdit::ramp(c,*values.ramps.get(r)))
        }).collect(), instances: self.overrides.entries() }
    }
    pub fn restore_settings(&mut self, settings: &SettingsSnapshot) -> Result<(),String> {
        let mut overrides = UiOverrides::default();
        let mut keys = std::collections::HashSet::new();
        for edit in &settings.globals {
            if edit.inherit || !appearance::supported(0,edit.control) || !keys.insert(edit.control.key()) { return Err("invalid global settings entry".into()); }
            validate_global(*edit)?;
        }
        let mut targets = std::collections::HashSet::new();
        for (id, edits) in &settings.instances {
            if !targets.insert(*id) { return Err("duplicate instance settings".into()); }
            let mut fields = std::collections::HashSet::new();
            for edit in edits {
                if edit.inherit || edit.ramp.is_some() || !fields.insert(edit.control.key()) { return Err("invalid instance settings entry".into()); }
                overrides.set(*id,edit.control,edit.value)?;
            }
        }
        let target = self.target_index; self.target_index = 0;
        self.overrides = overrides;
        self.ui_light_gains = None;
        self.apply_panel_edit(PanelEdit::scalar(Control::Defaults,0.0))?;
        for edit in &settings.globals { self.apply_panel_edit(*edit)?; }
        self.target_index = target;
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
            let coating = is_coating_control(c);
            let before = (coating || c == Control::Defaults).then(|| self.element_values(id));
            let changed = if c == Control::Defaults {
                if edit.ramp.is_some() || edit.inherit || !edit.value.is_finite() { return Err("invalid defaults action".into()); }
                self.overrides.clear_target(id)
            } else if !appearance::supported(id,c) || edit.ramp.is_some() { return Err("unsupported instance parameter".into()); }
            else if edit.inherit { self.overrides.clear(id,c) }
            else { self.overrides.set(id,c,edit.value)? };
            if changed {
                if is_lamp_control(c) || c == Control::Defaults { self.ui_light_gains = None; }
                if is_lamp_control(c) && id != 3001 {
                    self.reapply_ui_lights()?;
                    return Ok(true);
                }
                if c == Control::Glass || (c == Control::Defaults && (3000..=3003).contains(&id)) { self.end_drag(false); }
                if let Some(before) = before {
                    let after = self.element_values(id);
                    if coating {
                        self.display_dirty |= before.get(c) != after.get(c);
                        self.check_error()?;
                        return Ok(true);
                    }
                    // Instance Defaults can clear coating and optical overrides together.
                    // Compare only previously overridden fields; retain sparse metadata even
                    // when a cleared value already matched its inherited value.
                    let mut optics_changed = false;
                    for &control in appearance::persistent_controls() {
                        if before.override_mask & (1u64 << control as u32) == 0 || before.get(control) == after.get(control) { continue; }
                        if is_coating_control(control) { self.display_dirty = true; }
                        else if !is_lamp_control(control) || id == 3001 { optics_changed = true; }
                    }
                    if !optics_changed {
                        self.reapply_ui_lights()?;
                        self.check_error()?;
                        return Ok(true);
                    }
                }
                self.ui_dirty = true;
                self.sync_appearances()?;
            }
            return Ok(true);
        }
        if edit.inherit { return Err("global defaults have no parent override".into()); }
        if !appearance::supported(3001,c) { return Ok(false); }
        validate_global(edit)?;
        if self.global_panel_values(false).get(c) == edit.value { return Ok(true); }
        if c == Control::Glass { self.end_drag(false); }
        match c {
            Control::Glass => self.glass = edit.value!=0.0,
            Control::EdgeWidth => self.glass_edge_width = edit.value,
            Control::GlassRed => self.glass_color[0] = edit.value,
            Control::GlassGreen => self.glass_color[1] = edit.value,
            Control::GlassBlue => self.glass_color[2] = edit.value,
            Control::Opacity => self.glass_opacity = edit.value,
            Control::ReflectionStrength => self.reflection_strength = edit.value,
            Control::ReflectionRoughness => self.glass_roughness = edit.value,
            Control::BackgroundBlur => self.background_blur = edit.value,
            Control::UiBrightness => self.ui_brightness = edit.value,
            Control::UiRed => self.ui_color[0] = edit.value, Control::UiGreen => self.ui_color[1] = edit.value, Control::UiBlue => self.ui_color[2] = edit.value,
            Control::GlassBrightness => self.glass_brightness = edit.value,
            _ => unreachable!(),
        }
        if is_lamp_control(c) { self.ui_light_gains = None; }
        if is_coating_control(c) {
            // A global value masked by every instance still belongs to the snapshot.
            let inherits = (3000..=3003).any(|id| self.element_values(id).override_mask & (1u64 << c as u32) == 0);
            self.display_dirty |= inherits;
            self.check_error()?;
        } else {
            self.ui_dirty = true;
            self.sync_appearances()?;
        }
        Ok(true)
    }
    pub(super) fn sync_appearances(&mut self) -> Result<(),String> {
        for id in 3000..=3003 {
            let v = self.element_values(id);
            let (geometry,material) = self.scene.set_ui_appearance(id as u32,v.glass_edge_width,v.reflection_roughness,v.reflection_strength)?;
            self.geometry_dirty |= geometry; self.materials_dirty |= material;
            if geometry || material { self.ui_dirty = true; }
        }
        let raw = self.ui_material_input;
        self.set_ui_materials(raw)?;
        self.reapply_ui_lights()
    }
    pub fn set_ui_materials(&mut self, snapshot: crate::ui_material::UiMaterialSnapshot) -> Result<(),String> {
        snapshot.validate()?;
        let mut effective = snapshot;
        if let Some(emission) = &mut effective.emission { emission.power *= self.element_values(3001).ui_brightness; }
        let color = self.element_values(3001).ui_color;
        if color != self.ui_material_color {
            self.ui_material_color = color;
            self.ui_dirty = true;
        }
        self.set_ui_materials_inner(effective)?;
        self.ui_material_input = snapshot;
        Ok(())
    }
    /// Validate and replace the layout-owned lamps atomically, preserving source order.
    pub fn set_ui_lights(&mut self, lights: &[UiLight]) -> Result<bool,String> {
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
        let changed = self.set_ui_lights_inner(&effective)?;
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
    matches!(control, Control::UiBrightness | Control::UiRed | Control::UiGreen | Control::UiBlue)
}
fn is_coating_control(control: Control) -> bool {
    matches!(control, Control::GlassRed | Control::GlassGreen | Control::GlassBlue | Control::Opacity)
}

fn validate_global(edit: PanelEdit) -> Result<(),String> {
    use Control::*;
    if edit.control.ramp_target().is_some() { return if edit.ramp.is_some_and(|r|r.validate()) {Ok(())} else {Err("invalid saved ramp".into())}; }
    if edit.ramp.is_some() || !edit.value.is_finite() { return Err("invalid saved scalar".into()); }
    let x=edit.value;
    let valid = match edit.control {
        Paused|AntiAlias|Glass => x==0.0||x==1.0,
        CurveBrightness|ReflectionStrength|UiBrightness|GlassBrightness => (0.0..=4.0).contains(&x),
        CurveWidth|ParticleSize => (0.25..=4.0).contains(&x),
        CurveSaturation|ParticleSaturation => (0.0..=2.0).contains(&x),
        ParticleBrightness => (0.0..=6.0).contains(&x), MotionSpeed => (0.0..=3.0).contains(&x),
        AaStrength|GlassRed|GlassGreen|GlassBlue|UiRed|UiGreen|UiBlue|Opacity|BackgroundBlur => (0.0..=1.0).contains(&x),
        AaThreshold => (0.01..=0.25).contains(&x), AaRadius => (0.5..=2.0).contains(&x),
        EdgeWidth => (0.004..=0.070).contains(&x), ReflectionRoughness => (0.0..=0.35).contains(&x),
        Sharpen => (0.0..=10.0).contains(&x), Exposure => (-6.0..=6.0).contains(&x), _ => false,
    };
    if valid {Ok(())} else {Err(format!("invalid saved {}",edit.control.key()))}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lamp_gains_preserve_order_inheritance_and_raw_validation() {
        let mut global = PanelValues::default();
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
    fn saved_display_and_optical_controls_enforce_bounds() {
        assert!(validate_global(PanelEdit::scalar(Control::AntiAlias, 0.5)).is_err());
        for (control, min, max) in [
            (Control::AaStrength, 0.0, 1.0), (Control::AaThreshold, 0.01, 0.25), (Control::AaRadius, 0.5, 2.0),
            (Control::Sharpen, 0.0, 10.0), (Control::ReflectionRoughness, 0.0, 0.35),
        ] {
            for value in [min, max] {
                assert!(validate_global(PanelEdit::scalar(control, value)).is_ok());
            }
            for value in [min - 0.01, max + 0.01, f32::NAN] {
                assert!(validate_global(PanelEdit::scalar(control, value)).is_err());
            }
        }
    }
}
