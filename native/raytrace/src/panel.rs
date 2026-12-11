//! Instance-local F12 panel model. Rendering and event ownership stay with the host.
use pion_ui::{ScalarRamp, animation::Disclosure, scroll::SmoothScroll};
use crate::control_spec::{GLASS_DISPERSION, slider_range as range};
use crate::ramps::{RampSet, RampTarget};
use crate::panel_layout::{Category, CATEGORIES, SECTION_COUNT, sections};

// Keep the legacy discriminants as well as the keys in appearance.rs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Control { CurveBrightnessRamp, CurveWidthRamp, CurveSaturationRamp, ParticleBrightnessRamp, ParticleSizeRamp, ParticleSaturationRamp, Paused, CurveBrightness, CurveWidth, CurveSaturation, ParticleBrightness, ParticleSize, ParticleSaturation, MotionSpeed, AntiAlias, AaStrength, AaThreshold, AaRadius, Glass, EdgeWidth, GlassRed, GlassGreen, GlassBlue, Opacity, ReflectionStrength, ReflectionRoughness, BackgroundBlur, Exposure, Sharpen, UiRed, UiGreen, UiBlue, Defaults, Target, UiBrightness, GlassBrightness, GlassDispersion, UiLights, GlassReflections, BlurQuality, LightExposure = 40, LightAttenuation = 41, ReflectionExposure = 42, ReflectionAttenuation = 43 }
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelValues {
    pub ramps: RampSet,
    pub paused: bool, pub curve_brightness: f32, pub curve_width: f32, pub curve_saturation: f32,
    pub particle_brightness: f32, pub particle_size: f32, pub particle_saturation: f32, pub motion_speed: f32,
    pub anti_alias: bool, pub aa_strength: f32, pub aa_threshold: f32, pub aa_radius: f32,
    pub glass: bool, pub reflection_strength: f32, pub reflection_roughness: f32,
    pub background_blur: f32, pub glass_dispersion: f32, pub exposure: f32,
    pub glass_edge_width: f32, pub glass_color: [f32; 3], pub glass_opacity: f32, pub sharpen: f32,
    pub ui_brightness: f32, pub ui_color: [f32; 3], pub glass_brightness: f32,
    pub ui_lights: bool, pub glass_reflections: bool,
    pub blur_quality: u32,
    pub light_exposure: f32, pub light_attenuation: f32,
    pub reflection_exposure: f32, pub reflection_attenuation: f32,
    /// Selected global or measured element target.
    pub target_index: u32,
    // Fields authored at this target (theme-sensitive fields for the global target).
    pub override_mask: u64,
}
impl PanelValues {
    pub(crate) const BLUR_QUALITY_DEFAULT: u32 = 2;
    pub(crate) const BACKGROUND_BLUR_DEFAULT: f32 = 0.0;
    pub(crate) const GLASS_DISPERSION_DEFAULT: f32 = 0.5;
    pub(crate) fn has_override(&self, control: Control) -> bool { self.override_mask & control.bit() != 0 }
}
impl Default for PanelValues {
    fn default() -> Self {
        let aa = crate::antialias::AntiAliasing::default();
        Self { ramps: RampSet::default(), paused: false, curve_brightness: 1.0, curve_width: 1.0, curve_saturation: 1.0,
            particle_brightness: 1.0, particle_size: 1.0, particle_saturation: 1.0, motion_speed: 1.0,
            anti_alias: aa.enabled, aa_strength: aa.strength, aa_threshold: aa.threshold, aa_radius: aa.radius,
            glass: true, reflection_strength: crate::scene::GLASS_REFLECTANCE_DEFAULT, reflection_roughness: crate::scene::GLASS_ROUGHNESS_DEFAULT,
            background_blur: Self::BACKGROUND_BLUR_DEFAULT, glass_dispersion: Self::GLASS_DISPERSION_DEFAULT,
            exposure: 0.0, light_exposure: 0.0, light_attenuation: 0.0, reflection_exposure: 0.0, reflection_attenuation: 0.0, glass_edge_width: crate::scene::GLASS_EDGE_WIDTH_DEFAULT,
            glass_color: [1.0; 3], glass_opacity: 0.0, sharpen: 2.0, ui_brightness: 1.0, ui_color: [1.0; 3],
            glass_brightness: 1.0, ui_lights: true, glass_reflections: true, blur_quality: Self::BLUR_QUALITY_DEFAULT, target_index: 0, override_mask: 0 }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelEdit { pub control: Control, pub value: f32, pub ramp: Option<ScalarRamp>, pub inherit: bool }
impl PanelEdit {
    pub fn scalar(control: Control, value: f32) -> Self { Self { control, value, ramp: None, inherit: false } }
    pub fn ramp(control: Control, curve: ScalarRamp) -> Self { Self { control, value: 0.0, ramp: Some(curve), inherit: false } }
    pub fn inherit(control: Control) -> Self { Self { control, value: 0.0, ramp: None, inherit: true } }
}
impl Control {
    /// Unitless slider strength. The GPU receives the derived IOR half-spread.
    pub const GLASS_DISPERSION_RANGE: std::ops::RangeInclusive<f32> = GLASS_DISPERSION.min..=GLASS_DISPERSION.max;
    pub(crate) const THEMED_GLASS: [(Self, f32); 9] = [(Self::GlassRed, 0.18), (Self::GlassGreen, 0.17),
        (Self::GlassBlue, 0.155), (Self::Opacity, 0.64), (Self::ReflectionStrength, 0.14),
        (Self::ReflectionRoughness, 0.18), (Self::GlassBrightness, 0.90), (Self::BackgroundBlur, 0.40),
        (Self::GlassDispersion, PanelValues::GLASS_DISPERSION_DEFAULT)];
    pub(crate) fn bit(self) -> u64 { 1u64 << self as u32 }
    pub(crate) fn has_theme_default(self) -> bool { Self::THEMED_GLASS.iter().any(|&(c, _)| c == self) }
    pub(crate) fn has_sparse_default(self) -> bool {
        self.has_theme_default() || matches!(self, Self::LightExposure | Self::LightAttenuation
            | Self::ReflectionExposure | Self::ReflectionAttenuation)
    }

    #[cfg(test)]
    pub(crate) fn is_legacy_background(self) -> bool {
        matches!(self, Self::CurveBrightness | Self::CurveWidth | Self::CurveSaturation
            | Self::ParticleBrightness | Self::ParticleSize | Self::ParticleSaturation)
            || self.ramp_target().is_some()
    }

    pub fn ramp_target(self) -> Option<RampTarget> { Some(match self {
        Self::CurveBrightnessRamp => RampTarget::CurveBrightness, Self::CurveWidthRamp => RampTarget::CurveWidth,
        Self::CurveSaturationRamp => RampTarget::CurveSaturation, Self::ParticleBrightnessRamp => RampTarget::ParticleBrightness,
        Self::ParticleSizeRamp => RampTarget::ParticleSize, Self::ParticleSaturationRamp => RampTarget::ParticleSaturation,
        _ => return None,
    }) }
}
#[derive(Clone, Copy, Debug)]
pub struct Rect { pub x: f32, pub y: f32, pub width: f32, pub height: f32 }
pub enum DrawCommand {
    Rect { bounds: Rect, color: [f32; 4], clip: Rect },
    Text { position: [f32; 2], text: String, color: [f32; 4], font_size: f32, clip: Rect },
}
#[derive(Default)]
pub struct PanelDraw { pub commands: Vec<DrawCommand> }
pub enum PanelKey { Tab, Left, Right, Up, Down, Home, End, Insert, Delete, Interpolation, Activate }

#[cfg(test)]
use crate::appearance::persistent_controls;
const ROW: f32 = 44.0;
const SHORT_ROW: f32 = 32.0;
const SECTION_ROW: f32 = 30.0;

pub(crate) fn header_height(size: (u32, u32)) -> f32 { 100.0_f32.min(size.1 as f32 * 0.30) }
const FOOTER: f32 = 30.0;

impl Rect {
    fn has(self, p: [f32; 2]) -> bool { p[0].is_finite() && p[1].is_finite() && p[0] >= self.x && p[0] < self.x + self.width && p[1] >= self.y && p[1] < self.y + self.height }
}
fn compact(size: (u32, u32)) -> bool { size.0 < 260 || size.1 < 180 }
fn panel_rect(size: (u32, u32)) -> Rect {
    let width = (size.0 as f32).min(380.0);
    Rect { x: size.0 as f32 - width, y: 0.0, width, height: size.1 as f32 }
}
fn category_rect(category: Category, size: (u32, u32)) -> Rect {
    let p = panel_rect(size); let h = header_height(size); let title = h * 0.32;
    let w = p.width / CATEGORIES.len() as f32;
    Rect { x: p.x + category.index() as f32 * w, y: title, width: w, height: h - title }
}
fn category_at(position: [f32;2], size: (u32,u32)) -> Option<Category> {
    CATEGORIES.iter().copied().find(|&c| category_rect(c, size).has(position))
}
fn viewport(size: (u32, u32)) -> Rect {
    let p = panel_rect(size);
    let top = header_height(size);
    let footer = FOOTER.min(p.height * 0.15);
    Rect { x: p.x, y: top, width: p.width, height: (p.height - top - footer).max(0.0) }
}
fn slider(c: Control) -> bool { range(c).is_some() }
fn label(c: Control) -> &'static str { match c {
    Control::Paused => "暂停", Control::MotionSpeed => "运动速度",
    Control::CurveBrightness | Control::CurveWidth | Control::CurveSaturation | Control::ParticleBrightness | Control::ParticleSize | Control::ParticleSaturation
    | Control::CurveBrightnessRamp | Control::CurveWidthRamp | Control::CurveSaturationRamp | Control::ParticleBrightnessRamp | Control::ParticleSizeRamp | Control::ParticleSaturationRamp
        => unreachable!("legacy preference is not a panel row"),
    Control::AntiAlias => "边缘抗锯齿", Control::AaStrength => "AA 强度",
    Control::AaThreshold => "AA 阈值", Control::AaRadius => "AA 半径",
    Control::Glass => "玻璃", Control::EdgeWidth => "光学边宽",
    Control::GlassRed => "玻璃颜色 R", Control::GlassGreen => "玻璃颜色 G", Control::GlassBlue => "玻璃颜色 B",
    Control::Opacity => "玻璃不透明度", Control::Sharpen => "锐化", Control::ReflectionStrength => "反射强度",
    Control::ReflectionRoughness => "反射粗糙度", Control::BackgroundBlur => "毛玻璃模糊", Control::GlassDispersion => "色散强度",
    Control::Exposure => "曝光", Control::Defaults => "恢复默认",
    Control::LightExposure => "光源曝光(EV)", Control::LightAttenuation => "光源衰减",
    Control::ReflectionExposure => "反光曝光(EV)", Control::ReflectionAttenuation => "反光衰减",
    Control::Target => "对象", Control::UiBrightness => "光源亮度", Control::UiRed => "光源颜色 R (倍率)", Control::UiGreen => "光源颜色 G (倍率)", Control::UiBlue => "光源颜色 B (倍率)", Control::GlassBrightness => "透射亮度",
    Control::UiLights => "动态灯光", Control::GlassReflections => "玻璃反射", Control::BlurQuality => "模糊质量",
} }
fn value(c: Control, v: &PanelValues) -> f32 { match c {
    Control::CurveBrightnessRamp | Control::CurveWidthRamp | Control::CurveSaturationRamp | Control::ParticleBrightnessRamp | Control::ParticleSizeRamp | Control::ParticleSaturationRamp => 0.0,
    Control::Paused => v.paused as u8 as f32, Control::MotionSpeed => v.motion_speed,
    Control::CurveBrightness => v.curve_brightness, Control::CurveWidth => v.curve_width, Control::CurveSaturation => v.curve_saturation,
    Control::ParticleBrightness => v.particle_brightness, Control::ParticleSize => v.particle_size, Control::ParticleSaturation => v.particle_saturation,
    Control::AntiAlias => v.anti_alias as u8 as f32,
    Control::AaStrength => v.aa_strength, Control::AaThreshold => v.aa_threshold, Control::AaRadius => v.aa_radius,
    Control::Glass => v.glass as u8 as f32,
    Control::EdgeWidth => v.glass_edge_width, Control::GlassRed => v.glass_color[0],
    Control::GlassGreen => v.glass_color[1], Control::GlassBlue => v.glass_color[2],
    Control::Opacity => v.glass_opacity, Control::Sharpen => v.sharpen,
    Control::ReflectionStrength => v.reflection_strength, Control::ReflectionRoughness => v.reflection_roughness,
    Control::BackgroundBlur => v.background_blur, Control::GlassDispersion => v.glass_dispersion,
    Control::Exposure => v.exposure,
    Control::LightExposure => v.light_exposure, Control::LightAttenuation => v.light_attenuation,
    Control::ReflectionExposure => v.reflection_exposure, Control::ReflectionAttenuation => v.reflection_attenuation,
    Control::Defaults => 0.0,
    Control::Target => v.target_index as f32, Control::UiBrightness => v.ui_brightness,
    Control::UiRed => v.ui_color[0], Control::UiGreen => v.ui_color[1], Control::UiBlue => v.ui_color[2],
    Control::GlassBrightness => v.glass_brightness,
    Control::UiLights => v.ui_lights as u8 as f32,
    Control::GlassReflections => v.glass_reflections as u8 as f32,
    Control::BlurQuality => v.blur_quality as f32,
} }
impl PanelValues { pub fn get(&self, control: Control) -> f32 { value(control, self) } }
fn fraction(c: Control, v: f32) -> f32 {
    let Some(r) = range(c) else { return 0.0; };
    (r.constrain(v).unwrap_or(r.min) - r.min) / (r.max - r.min)
}
fn from_fraction(c: Control, fraction: f32) -> Option<f32> {
    if !fraction.is_finite() { return None; }
    let f = fraction.clamp(0.0, 1.0);
    let r = range(c)?;
    r.constrain(r.min + f * (r.max - r.min))
}
fn track(size: (u32, u32)) -> (f32, f32) {
    let p = panel_rect(size);
    let inset = 20.0_f32.min(p.width * 0.25);
    (p.x + inset, (p.width - inset * 2.0).max(1.0))
}
#[derive(Clone, Copy)]
struct Drag { control: Control, before: f32, last: f32, inherited: bool }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus { Category(Category), Section(usize), Control(Control) }
#[derive(Clone, Copy)]
struct Item { focus: Focus, top: f32, height: f32, body_clip: Option<(f32, f32)>, selectable: bool }
impl Item {
    fn new(focus: Focus, top: f32, height: f32) -> Self {
        Self { focus, top, height, body_clip: None, selectable: true }
    }
    fn end(self) -> f32 {
        let bottom = self.top + self.height;
        self.body_clip.map_or(bottom, |(_, end)| bottom.min(end))
    }
    fn clip(self, view: Rect, scroll: f32) -> Rect { list_clip(view, scroll, self.top, self.end()) }
    fn fully_visible(self, view: Rect, scroll: f32) -> bool {
        // Reveal computes scroll by subtracting the viewport height; allow the
        // subpixel floating-point round trip at its boundary.
        self.selectable && self.top >= scroll && self.top + self.height <= scroll + view.height + 0.0001
    }
}
fn list_clip(view: Rect, scroll: f32, top: f32, bottom: f32) -> Rect {
    let y = (view.y + (top - scroll)).max(view.y);
    let end = (view.y + (bottom - scroll)).min(view.y + view.height);
    Rect { y, height: (end - y).max(0.0), ..view }
}
struct ListLayout { items: Vec<Item>, height: f32 }
pub struct Panel { open: bool, focus: Option<Focus>, category: Category, scroll: [SmoothScroll; CATEGORIES.len()], folds: [Disclosure; SECTION_COUNT], drag: Option<Drag>, target_index: u32 }
impl Default for Panel {
    fn default() -> Self { Self { open: false, focus: None, category: Category::Render, scroll: std::array::from_fn(|_| SmoothScroll::default()), folds: std::array::from_fn(|_| Disclosure::new(true)), drag: None, target_index: 0 } }
}
impl Panel {
    pub fn is_open(&self) -> bool { self.open }
    pub fn toggle(&mut self) -> Option<PanelEdit> {
        let edit = self.cancel_drag();
        self.advance_folds(0.0, true);
        self.open = !self.open; self.focus = None; edit
    }
    pub fn cancel_drag(&mut self) -> Option<PanelEdit> {
        self.cancel_scrolling();
        self.drag.take().map(|d| if d.inherited { PanelEdit::inherit(d.control) } else { PanelEdit::scalar(d.control, d.before) })
    }
    pub fn is_dragging(&self) -> bool { self.drag.is_some() }
    /// Cancel the active transaction and reconcile focus after a surface size change.
    pub fn reflow(&mut self, size: (u32, u32)) -> Option<PanelEdit> {
        let rollback = self.cancel_drag();
        if compact(size) {
            self.advance_folds(0.0, true);
        } else {
            if matches!(self.focus, Some(Focus::Section(_) | Focus::Control(_))) && !self.layout().items.iter().any(|item| item.selectable && Some(item.focus) == self.focus) { self.focus = None; }
            let i = self.category.index();
            self.sync_scroll_bounds(size);
            self.scroll[i].cancel();
            if let Some(focus) = self.focus { self.reveal(focus, size); }
        }
        rollback
    }
    pub fn contains(&self, position: [f32; 2], size: (u32, u32)) -> bool {
        self.open && if compact(size) { Rect { x: 0.0, y: 0.0, width: size.0 as f32, height: size.1 as f32 }.has(position) } else { panel_rect(size).has(position) }
    }
    pub fn pointer_down(&mut self, position: [f32; 2], size: (u32, u32), values: &PanelValues) -> (bool, Option<PanelEdit>) {
        self.cancel_scrolling();
        if !self.is_dragging() { self.set_target(values.target_index); }
        if self.open && compact(size) { return (true, self.cancel_drag()); }
        if self.is_dragging() { return (true, None); }
        if !self.contains(position, size) { return (false, None); }
        if let Some(category) = category_at(position, size) {
            self.focus = Some(Focus::Category(category));
            return (true, self.change_category(category));
        }
        let view = self.list_viewport(size);
        if !view.has(position) { return (true, None); }
        let layout = self.layout();
        let scroll = self.scroll_position(view, &layout);
        let Some(item) = layout.items.into_iter().find(|item| {
            (matches!(item.focus, Focus::Section(_)) || item.fully_visible(view, scroll))
                && item.clip(view, scroll).has(position)
        }) else { return (true, None); };
        self.focus = Some(item.focus);
        let c = match item.focus {
            Focus::Section(id) => return (true, self.toggle_section(id)),
            Focus::Control(c) => c,
            Focus::Category(_) => return (true, None),
        };
        if c == Control::Target {
            let next = (values.target_index as usize + 1) % crate::appearance::UI_TARGETS.len();
            self.set_target(next as u32);
            return (true, Some(PanelEdit::scalar(c, next as f32)));
        }
        let before = value(c, values);
        if slider(c) {
            let (x, w) = track(size);
            let Some(next) = from_fraction(c, (position[0] - x) / w) else { return (true, None); };
            let r = range(c).expect("slider range");
            let before = if before.is_finite() && (r.min..=r.max).contains(&before) { before } else { next };
            let inherited = (values.target_index != 0 || c.has_sparse_default())
                && !values.has_override(c);
            self.drag = Some(Drag { control: c, before, last: next, inherited });
            (true, Some(PanelEdit::scalar(c, next)))
        } else {
            let next = match c { Control::Defaults => 0.0, _ => if before > 0.5 { 0.0 } else { 1.0 } };
            (true, Some(PanelEdit::scalar(c, next)))
        }
    }
    pub fn pointer_move(&mut self, position: [f32; 2], size: (u32, u32)) -> Option<PanelEdit> {
        if compact(size) { return self.cancel_drag(); }
        let drag = self.drag.as_mut()?;
        let (x, width) = track(size);
        let next = from_fraction(drag.control, (position[0] - x) / width)?;
        if next == drag.last { return None; }
        drag.last = next;
        Some(PanelEdit::scalar(drag.control, next))
    }
    pub fn pointer_up(&mut self, position: [f32; 2], size: (u32, u32)) -> Option<PanelEdit> {
        if compact(size) { return self.cancel_drag(); }
        let changed = self.pointer_move(position, size);
        let drag = self.drag.take()?;
        Some(changed.unwrap_or(PanelEdit::scalar(drag.control, drag.last)))
    }
    pub fn scroll(&mut self, delta: f32, size: (u32, u32)) -> bool {
        if !self.open { return false; }
        if compact(size) { return true; }
        if !delta.is_finite() { return false; }
        if !self.is_dragging() { self.sync_scroll_bounds(size); self.scroll[self.category.index()].scroll_by(f64::from(delta), true); }
        true
    }
    pub fn scroll_at(&mut self, delta: f32, position: [f32; 2], size: (u32, u32)) -> bool {
        self.scroll_smooth_at(delta, position, size, true)
    }
    pub fn scroll_smooth_at(&mut self, delta: f32, position: [f32; 2], size: (u32, u32), precise: bool) -> bool {
        if !self.open { return false; }
        if compact(size) { return true; }
        if !delta.is_finite() || delta == 0.0 || self.is_dragging() { return false; }
        if !self.list_viewport(size).has(position) { return false; }
        // The moving list changes its scroll range every frame, retiring smooth
        // targets. Follow the wheel directly during the fold.
        let direct = precise || self.folds_moving();
        self.sync_scroll_bounds(size) | self.scroll[self.category.index()].scroll_by(f64::from(delta), direct)
    }
    fn sync_scroll_bounds(&mut self, size: (u32,u32)) -> bool {
        let max = f64::from(self.max_scroll(size));
        self.scroll[self.category.index()].set_bounds(0.0, max)
    }
    pub fn cancel_scrolling(&mut self) -> bool {
        let mut active = false;
        for scroll in &mut self.scroll { active |= scroll.cancel(); }
        active
    }
    pub fn scroll_animating(&self) -> bool {
        self.open && self.scroll[self.category.index()].is_animating()
    }
    fn folds_moving(&self) -> bool {
        self.open && self.visible_sections().any(|s| self.folds[s.id].moving())
    }
    pub fn motion_animating(&self) -> bool {
        self.scroll_animating() || self.folds_moving()
    }
    /// Settle the disclosure intent without spending hidden/inactive time or continuing wheel momentum.
    pub fn settle_motion(&mut self, size: (u32,u32)) -> bool {
        self.cancel_scrolling();
        self.update_folds(0.0, size, true)
    }
    pub fn advance_scroll(&mut self, dt: f64, size: (u32,u32), animate: bool) -> bool {
        if !self.open || compact(size) { return self.settle_motion(size); }
        let folded = self.update_folds(dt, size, !animate);
        if self.is_dragging() { self.cancel_scrolling(); return folded; }
        folded | self.sync_scroll_bounds(size) | self.scroll[self.category.index()].advance(dt, animate)
    }
    fn advance_folds(&mut self, dt: f64, immediate: bool) -> bool {
        let mut changed = false;
        for section in sections(self.category) {
            changed |= self.folds[section.id].advance(dt, immediate);
        }
        changed
    }
    fn update_folds(&mut self, dt: f64, size: (u32,u32), immediate: bool) -> bool {
        if !self.open || compact(size) { self.advance_folds(0.0, true); return false; }
        if !self.folds_moving() { return false; }
        // Keep an already-visible focus (including a captured slider) reachable as rows reflow.
        // Do not undo a user scroll away from focus.
        let keep = self.focus.filter(|&focus| self.focus_visible(focus, size));
        if !self.advance_folds(dt, immediate) { return false; }
        self.sync_scroll_bounds(size);
        if let Some(focus) = keep { self.reveal(focus, size); }
        true
    }
    fn list_viewport(&self, size: (u32, u32)) -> Rect { viewport(size) }
    fn target_id(&self) -> u64 {
        crate::appearance::UI_TARGETS.get(self.target_index as usize).map_or(0, |v| v.0)
    }
    fn set_target(&mut self, index: u32) {
        if self.target_index != index {
            self.advance_folds(0.0, true);
            self.target_index = index;
        }
    }
    fn control_visible(&self, id: u64, c: Control) -> bool {
        id == 0 || crate::appearance::supported(id, c)
    }
    fn visible_sections(&self) -> impl Iterator<Item = &'static crate::panel_layout::Section> {
        let id = self.target_id();
        sections(self.category).iter().filter(move |s| s.controls.iter().any(|&c| self.control_visible(id, c)))
    }
    fn layout(&self) -> ListLayout {
        let mut items = vec![Item::new(Focus::Control(Control::Target), 0.0, SHORT_ROW)];
        let mut top = SHORT_ROW;
        let id = self.target_id();
        for section in self.visible_sections() {
            items.push(Item::new(Focus::Section(section.id), top, SECTION_ROW));
            top += SECTION_ROW;
            let fold = &self.folds[section.id];
            if fold.amount <= 0.0 { continue; }
            let rows = section.controls.iter().copied().filter(|&c| self.control_visible(id, c))
                .map(|c| (c, if slider(c) { ROW } else { SHORT_ROW }));
            let shown = rows.clone().map(|(_, h)| h).sum::<f32>() * fold.amount;
            let end = top + shown;
            let mut offset = 0.0;
            for (c, height) in rows {
                if offset >= shown { break; }
                let mut item = Item::new(Focus::Control(c), top + offset, height);
                offset += height;
                item.selectable = fold.open && offset <= shown;
                item.body_clip = (fold.amount < 1.0).then_some((top, end));
                items.push(item);
            }
            top = end;
        }
        if id != 0 {
            items.push(Item::new(Focus::Control(Control::Defaults), top, SHORT_ROW));
            top += SHORT_ROW;
        }
        ListLayout { items, height: top }
    }
    fn max_scroll(&self, size: (u32, u32)) -> f32 {
        (self.layout().height - self.list_viewport(size).height).max(0.0)
    }
    fn scroll_position(&self, view: Rect, layout: &ListLayout) -> f32 {
        (self.scroll[self.category.index()].position() as f32).clamp(0.0, (layout.height - view.height).max(0.0))
    }
    fn focus_visible(&self, focus: Focus, size: (u32,u32)) -> bool {
        let layout = self.layout();
        let view = self.list_viewport(size);
        let scroll = self.scroll_position(view, &layout);
        layout.items.iter().any(|i| i.focus == focus && (i.fully_visible(view, scroll)
            || (matches!(focus, Focus::Section(_)) && i.clip(view, scroll).height > 0.0)))
    }
    fn reveal(&mut self, focus: Focus, size: (u32, u32)) {
        let layout = self.layout();
        let Some(item) = layout.items.iter().find(|i| i.selectable && i.focus == focus) else { return; };
        let view = self.list_viewport(size); let i = self.category.index();
        let mut scroll = self.scroll_position(view, &layout);
        if item.top < scroll { scroll = item.top; }
        if item.top + item.height > scroll + view.height { scroll = item.top + item.height - view.height; }
        self.scroll[i].set_bounds(0.0, f64::from((layout.height - view.height).max(0.0)));
        self.scroll[i].jump_to(f64::from(scroll));
    }
    #[cfg(test)]
    fn items(&self) -> Vec<Item> { self.layout().items }
    #[cfg(test)]
    fn current_scroll(&self, size: (u32,u32)) -> f32 { self.scroll_position(self.list_viewport(size), &self.layout()) }
    fn change_category(&mut self, category: Category) -> Option<PanelEdit> {
        self.focus = Some(Focus::Category(category));
        if self.category == category { return None; }
        let rollback = self.cancel_drag();
        self.advance_folds(0.0, true);
        self.category = category; rollback
    }
    fn toggle_section(&mut self, id: usize) -> Option<PanelEdit> {
        let rollback = self.cancel_drag();
        if self.folds[id].open {
            if let Some(section) = sections(self.category).iter().find(|s| s.id == id) {
                if matches!(self.focus, Some(Focus::Control(c)) if section.controls.contains(&c)) { self.focus = Some(Focus::Section(id)); }
            }
        }
        self.folds[id].toggle(false);
        rollback
    }
    pub fn key(&mut self, key: PanelKey, shift: bool, values: &PanelValues, size: (u32, u32)) -> Option<PanelEdit> {
        if !self.open { return None; }
        if compact(size) { return self.cancel_drag(); }
        self.cancel_scrolling();
        if !self.is_dragging() { self.set_target(values.target_index); }
        if matches!(key, PanelKey::Tab) {
            let rollback = self.cancel_drag();
            let mut order: Vec<Focus> = CATEGORIES.iter().copied().map(Focus::Category).collect();
            let height = self.list_viewport(size).height;
            order.extend(self.layout().items.iter().filter(|i| i.selectable && i.height <= height).map(|i| i.focus));
            let index = self.focus.and_then(|f| order.iter().position(|&x| x == f));
            let next = match (index, shift) { (None, false) => 0, (None, true) => order.len()-1, (Some(i), false) => (i+1)%order.len(), (Some(i), true) => (i+order.len()-1)%order.len() };
            self.focus = Some(order[next]); self.reveal(order[next], size); return rollback;
        }
        if self.is_dragging() { return None; }
        let c = match self.focus? {
            Focus::Category(category) => { if matches!(key, PanelKey::Activate) { return self.change_category(category); } return None; },
            Focus::Section(id) => {
                if matches!(key, PanelKey::Activate) && self.focus_visible(Focus::Section(id), size) { return self.toggle_section(id); }
                return None;
            },
            Focus::Control(c) => c,
        };
        if !self.focus_visible(Focus::Control(c), size) { return None; }
        if c == Control::Target {
            let count = crate::appearance::UI_TARGETS.len() as u32;
            let next = match key { PanelKey::Left => (values.target_index + count - 1) % count, PanelKey::Right | PanelKey::Activate => (values.target_index + 1) % count, PanelKey::Home => 0, PanelKey::End => count - 1, _ => return None };
            self.set_target(next);
            return Some(PanelEdit::scalar(c, next as f32));
        }
        if matches!(c, Control::BlurQuality | Control::LightExposure | Control::LightAttenuation
            | Control::ReflectionExposure | Control::ReflectionAttenuation)
            && matches!(key, PanelKey::Delete) { return Some(PanelEdit::inherit(c)); }
        if values.target_index != 0 && matches!(key, PanelKey::Delete) && c != Control::Defaults { return Some(PanelEdit::inherit(c)); }
        let current = value(c, values);
        let next = if slider(c) {
            let r = range(c)?;
            let current = r.constrain(current)?;
            r.constrain(match key { PanelKey::Left => current-r.step, PanelKey::Right => current+r.step, PanelKey::Home => r.min, PanelKey::End => r.max, _ => return None })?
        } else {
            if !matches!(key, PanelKey::Activate) { return None; }
            match c { Control::Defaults => 0.0, _ => if current > 0.5 { 0.0 } else { 1.0 } }
        };
        Some(PanelEdit::scalar(c, next))
    }
    pub fn draw(&self, size: (u32, u32), values: &PanelValues, forced_colors: bool) -> PanelDraw {
        let mut out = PanelDraw::default();
        if !self.open { return out; }
        let p = panel_rect(size); let view = self.list_viewport(size);
        let bg = if forced_colors { [0.0,0.0,0.0,1.0] } else { [0.025,0.055,0.10,0.97] };
        let fg = [1.0,1.0,1.0,1.0];
        let accent = if forced_colors { fg } else { [0.28,0.9,0.95,1.0] };
        let muted = if forced_colors { fg } else { [0.63,0.74,0.82,1.0] };
        let rect = |out: &mut PanelDraw, bounds, color, clip| out.commands.push(DrawCommand::Rect { bounds, color, clip });
        let text = |out: &mut PanelDraw, position, text: String, color, font_size, clip| out.commands.push(DrawCommand::Text { position, text, color, font_size, clip });
        rect(&mut out, p, bg, p);
        if compact(size) {
            text(&mut out, [p.x+4.0, 4.0], "请放大窗口调参".into(), fg, 12.0, p);
            return out;
        }
        let header = Rect { height: header_height(size), ..p };
        text(&mut out, [p.x+16.0, 4.0], "F12 参数".into(), fg, 16.0, header);
        for category in CATEGORIES {
            let tab = category_rect(category, size);
            if category == self.category { rect(&mut out, tab, if forced_colors { [0.22,0.22,0.22,1.0] } else { [0.12,0.25,0.30,1.0] }, header); }
            if self.focus == Some(Focus::Category(category)) { rect(&mut out, Rect { y: tab.y+tab.height-2.0, height:2.0, ..tab }, accent, header); }
            text(&mut out, [tab.x+10.0, tab.y+4.0], category.label().into(), fg, 13.0, header);
        }
        let layout = self.layout();
        let scroll = self.scroll_position(view, &layout);
        for item in layout.items {
            let y = view.y + (item.top - scroll);
            if item.clip(view, scroll).height <= 0.0 { continue; }
            // All children share their moving group's scissor. Settled groups
            // still batch under the list scissor.
            let view = item.body_clip.map_or(view, |(top, end)| list_clip(view, scroll, top, end));
            let inset = 12.0_f32.min(p.width * 0.25);
            let row = Rect { x: p.x+inset, y: y+2.0, width: (p.width-inset*2.0).max(0.0), height: item.height-4.0 };
            if item.selectable && self.focus == Some(item.focus) {
                for edge in [Rect { height: 1.0, ..row }, Rect { y: row.y+row.height-1.0, height: 1.0, ..row }, Rect { width: 1.0, ..row }, Rect { x: row.x+row.width-1.0, width: 1.0, ..row }] { rect(&mut out, edge, accent, view); }
            }
            let c = match item.focus {
                Focus::Section(id) => {
                    if let Some(section) = sections(self.category).iter().find(|s| s.id == id) {
                        text(&mut out, [p.x+16.0,y+5.0], format!("{}  {}", if self.folds[id].open { "▾" } else { "▸" }, section.label), accent, 13.0, view);
                    }
                    continue;
                }
                Focus::Control(c) => c,
                Focus::Category(_) => continue,
            };
            let target = crate::appearance::UI_TARGETS.get(values.target_index as usize).unwrap_or(&crate::appearance::UI_TARGETS[0]);
            let title = if c == Control::Defaults && values.target_index != 0 {
                "恢复继承".into()
            } else if values.target_index != 0 && crate::appearance::supported(target.0, c) {
                format!("{} · {}", label(c), if values.has_override(c) { "覆盖" } else { "继承" })
            } else if c.has_theme_default() && !values.has_override(c) {
                format!("{} · 默认", label(c))
            } else { label(c).into() };
            text(&mut out, [p.x+20.0, y+4.0], title, fg, 14.0, view);
            let v = value(c, values);
            if c == Control::Target {
                text(&mut out, [p.x+(p.width-130.0).max(20.0), y+6.0], format!("{} ›", target.1), accent, 13.0, view);
                continue;
            }
            if slider(c) {
                let (x, w) = track(size); let f = fraction(c, v);
                let display = match c {
                    Control::GlassRed | Control::GlassGreen | Control::GlassBlue => format!("{:.0}", (v * 255.0).round()),
                    Control::BlurQuality => match v as u32 { 1 => "低 · 4 taps", 3 => "高 · 16 taps", _ => "中 · 8 taps" }.into(),
                    Control::AaThreshold => format!("{v:.4}"),
                    Control::EdgeWidth => format!("{v:.3}"),
                    _ => format!("{v:.2}"),
                };
                text(&mut out, [p.x+(p.width-72.0).max(20.0), y+6.0], display, muted, 13.0, view);
                rect(&mut out, Rect { x, y:y+32.0, width:w, height:3.0 }, muted, view);
                rect(&mut out, Rect { x, y:y+32.0, width:w*f, height:3.0 }, accent, view);
                rect(&mut out, Rect { x:(x+w*f-3.0).clamp(x, x+w-6.0_f32.min(w)), y:y+28.0, width:6.0_f32.min(w), height:11.0 }, accent, view);
            } else if c != Control::Defaults {
                text(&mut out, [p.x+(p.width-64.0).max(20.0), y+6.0], if v > 0.5 { "开" } else { "关" }.into(), accent, 14.0, view);
            }
        }
        let foot = Rect { x:p.x, y:view.y+view.height, width:p.width, height:(p.height-view.y-view.height).max(0.0) };
        text(&mut out, [p.x+16.0, foot.y+6.0], "Delete 恢复继承".into(), muted, 12.0, foot);
        out
    }
}

#[cfg(test)]
mod layout_tests {
    #[test]
    fn smooth_scroll_display_is_authoritative_and_interruptible() {
        let size = (500, 480); let mut p = super::Panel::default(); p.toggle();
        let pos = [300.0, 180.0];
        assert!(p.scroll_smooth_at(120.0,pos,size,false));
        assert_eq!(p.current_scroll(size),0.0); assert!(p.scroll_animating());
        p.advance_scroll(0.02,size,true); let displayed=p.current_scroll(size);
        assert!(displayed>0.0 && displayed<120.0);
        p.cancel_scrolling(); p.advance_scroll(1.0,size,true);
        assert_eq!(p.current_scroll(size),displayed); assert!(!p.scroll_animating());
        p.scroll_smooth_at(20.0,pos,size,true); assert!((p.current_scroll(size)-(displayed+20.0)).abs()<0.0001);
        p.scroll_smooth_at(40.0,pos,size,false); p.toggle(); assert!(!p.scroll_animating());
    }

    #[test]
    fn wheel_routes_to_list_once_and_ignores_panel_chrome() {
        let size = (500, 320);
        let mut p = Panel::default();
        p.toggle();
        let list = p.list_viewport(size);
        assert!(!p.scroll_smooth_at(80.0, [list.x + 5.0, list.y - 1.0], size, false));
        assert!(!p.scroll_animating());
        assert!(p.scroll_smooth_at(80.0, [list.x + 5.0, list.y + 5.0], size, false));
        assert!(p.scroll[p.category.index()].is_animating());
        p.advance_scroll(0.02, size, true);
        assert!(p.current_scroll(size) > 0.0);
    }
    use super::*;
    use crate::panel_layout::category_for;

    #[test]
    fn fold_reverses_in_place_and_partial_rows_are_draw_only() {
        let size = (800, 800);
        let values = PanelValues::default();
        let mut p = Panel::default(); p.toggle();
        let id = sections(Category::Render)[1].id;
        let next_id = sections(Category::Render)[2].id;
        let header = Focus::Section(id);
        let control = Focus::Control(Control::Sharpen);
        let view = p.list_viewport(size);
        let header_y = p.items().into_iter().find(|i| i.focus == header).unwrap().top + view.y;
        let header_hit = [view.x + 30.0, header_y + 8.0];
        assert_eq!(p.pointer_down(header_hit, size, &values), (true, None));
        assert!(p.motion_animating());
        assert!(!p.scroll_animating());
        assert!(p.advance_scroll(0.0425, size, true));
        let row = p.items().into_iter().find(|i| i.focus == control).unwrap();
        let clip = row.clip(view, 0.0);
        assert!(clip.height > 0.0 && clip.height < row.height);
        let next = p.items().into_iter().find(|i| i.focus == Focus::Section(next_id)).unwrap();
        assert_eq!(next.top, row.end());
        assert!(p.draw(size, &values, false).commands.iter().any(|c| matches!(c,
            DrawCommand::Text { text, clip: r, .. } if text == label(Control::Sharpen)
                && [r.x, r.y, r.width, r.height] == [clip.x, clip.y, clip.width, clip.height])));
        let row_hit = [header_hit[0], clip.y + clip.height * 0.5];
        assert_eq!(p.pointer_down(row_hit, size, &values), (true, None));
        assert_eq!(p.focus, Some(header));
        let amount = p.folds[id].amount;
        assert_eq!(p.pointer_down(header_hit, size, &values), (true, None));
        assert_eq!(p.folds[id].amount, amount);
        assert!(p.advance_scroll(0.02, size, true));
        assert!(p.folds[id].amount > amount && p.folds[id].amount < 1.0);
        assert_eq!(p.pointer_down(row_hit, size, &values), (true, None));
        assert_eq!(p.key(PanelKey::Tab, false, &values, size), None);
        assert_eq!(p.focus, Some(Focus::Section(next_id)));
        assert!(p.advance_scroll(0.18, size, true));
        assert!(!p.motion_animating());
        assert_eq!(p.pointer_down(row_hit, size, &values).1.unwrap().control, Control::Sharpen);
    }

    #[test]
    fn fold_intent_settles_on_immediate_draw_or_navigation() {
        let size = (800, 800);
        let mut p = Panel::default(); p.toggle();
        for category in CATEGORIES {
            p.change_category(category);
            let id = sections(category)[0].id;
            p.toggle_section(id);
            assert!(p.advance_scroll(0.0, size, false));
            assert_eq!(p.folds[id].amount, 0.0);
            assert!(!p.motion_animating());
            p.toggle_section(id);
            assert!(p.advance_scroll(0.09, size, true));
            assert!(p.folds[id].amount > 0.0 && p.folds[id].amount < 1.0);
            p.change_category(if category == Category::Scene { Category::Render } else { Category::Scene });
            assert_eq!(p.folds[id].amount, 1.0);
            assert!(!p.motion_animating());
        }
        p.toggle_section(0);
        assert!(p.settle_motion(size));
        assert!(!p.advance_scroll(1.0, size, true));
        p.toggle_section(0);
        p.reflow((259, 180));
        assert_eq!(p.folds[0].amount, 1.0);
        assert!(!p.motion_animating());
        p.toggle_section(0);
        p.toggle();
        assert_eq!(p.folds[0].amount, 0.0);
        assert!(!p.motion_animating());
    }

    #[test]
    fn instance_fields_offer_delete_to_restore_inheritance() {
        let mut panel = Panel::default(); panel.toggle(); panel.change_category(Category::Glass);
        let values = PanelValues { target_index: 3, ..PanelValues::default() };
        panel.set_target(values.target_index);
        for control in [Control::GlassBrightness, Control::GlassDispersion] {
            panel.focus = Some(Focus::Control(control));
            panel.reveal(panel.focus.unwrap(), (800, 800));
            assert_eq!(panel.key(PanelKey::Delete, false, &values, (800, 800)), Some(PanelEdit::inherit(control)));
        }
        assert!(!panel.items().iter().any(|i| i.focus == Focus::Control(Control::Exposure)));
    }
    #[test]
    fn global_glass_drag_rollback_restores_each_fields_source() {
        let size = (800, 1000);
        let mut panel = Panel::default();
        panel.toggle();
        panel.change_category(Category::Glass);
        let (x, width) = track(size);
        for control in persistent_controls().iter().copied().filter(|c| c.has_sparse_default()
            && crate::appearance::supported(3000, *c)) {
            let top = panel.items().into_iter().find(|i| i.focus == Focus::Control(control)).unwrap().top;
            let point = [x + width * 0.8, panel.list_viewport(size).y + top + 8.0];
            for override_mask in [0, control.bit()] {
                let values = PanelValues { override_mask, ..PanelValues::default() };
                let (hit, edit) = panel.pointer_down(point, size, &values);
                assert!(hit);
                assert_eq!(edit.unwrap().control, control);
                let rollback = if override_mask == 0 { PanelEdit::inherit(control) } else { PanelEdit::scalar(control, values.get(control)) };
                assert_eq!(panel.cancel_drag(), Some(rollback));
            }
        }
    }
    #[test]
    fn every_control_is_visible_in_its_category_and_tab_order() {
        let mut panel = Panel::default(); panel.toggle();
        let values = PanelValues::default(); let size = (800, 240);
        for category in CATEGORIES {
            panel.change_category(category);
            let items = panel.items();
            let controls: Vec<_> = items.iter().filter_map(|item| match item.focus { Focus::Control(c) => Some(c), _ => None }).collect();
            assert!(controls.iter().all(|&c| c == Control::Target || category_for(c) == category));
            panel.focus = None;
            let mut seen = Vec::new();
            for _ in 0..CATEGORIES.len() + items.len() {
                panel.key(PanelKey::Tab, false, &values, size);
                seen.push(panel.focus.unwrap());
            }
            for c in controls { assert!(seen.contains(&Focus::Control(c))); }
        }
        for c in persistent_controls().iter().copied().filter(|c| !c.is_legacy_background()).chain([Control::Defaults]) {
            panel.change_category(category_for(c));
            assert!(panel.items().iter().any(|item| item.focus == Focus::Control(c)));
        }
    }
    #[test]
    fn collapse_hides_controls_and_category_scroll_is_independent() {
        let mut panel = Panel::default(); panel.toggle(); let size = (800,180);
        let exposure = sections(Category::Render)[0].id;
        let sharpness = sections(Category::Render)[1].id;
        panel.scroll(1000.0,size); let render_scroll = panel.current_scroll(size);
        panel.toggle_section(exposure);
        assert!(panel.advance_scroll(0.0, size, false));
        assert!(!panel.items().iter().any(|i| i.focus == Focus::Control(Control::Exposure)));
        panel.focus = Some(Focus::Section(exposure));
        panel.key(PanelKey::Tab,false,&PanelValues::default(),size);
        assert_eq!(panel.focus, Some(Focus::Section(sharpness)));
        let navigated_scroll = panel.current_scroll(size);
        assert!(navigated_scroll < render_scroll);
        panel.change_category(Category::Glass); assert_eq!(panel.current_scroll(size),0.0);
        panel.scroll(1000.0,size); panel.change_category(Category::Render);
        panel.toggle_section(exposure); assert_eq!(panel.current_scroll(size),navigated_scroll);
        panel.toggle(); panel.toggle(); assert_eq!(panel.category,Category::Render);
    }
    #[test]
    fn small_viewport_tab_reveals_each_item_and_scroll_stays_bounded() {
        let mut p = Panel::default(); p.toggle(); let size = (500, 180);
        let values = PanelValues::default();
        assert_eq!(header_height((500, 1000)), 100.0);
        assert!((header_height(size)-54.0).abs() < 1.0e-4);
        for _ in 0..CATEGORIES.len() + p.items().len() {
            assert_eq!(p.key(PanelKey::Tab, false, &values, size), None);
            let scroll = p.current_scroll(size);
            assert!((0.0..=p.max_scroll(size)).contains(&scroll));
            if let Some(item) = p.items().iter().find(|i| Some(i.focus) == p.focus) {
                assert!(item.top >= scroll && item.top + item.height <= scroll + p.list_viewport(size).height);
            }
        }
        assert!(p.current_scroll(size) > 0.0);
    }
    #[test]
    fn drag_blocks_new_down_and_rolls_back_on_layout_change() {
        let mut panel = Panel::default(); panel.toggle(); let size = (800,800); let values = PanelValues::default();
        let item = panel.items().into_iter().find(|i| i.focus == Focus::Control(Control::Exposure)).unwrap();
        let y = panel.list_viewport(size).y + item.top + 8.0;
        assert!(panel.pointer_down([700.0,y],size,&values).1.is_some());
        assert!(panel.pointer_down([0.0,0.0],size,&values).0);
        assert_eq!(panel.change_category(Category::Glass),Some(PanelEdit::scalar(Control::Exposure,values.exposure)));
        assert!(panel.pointer_up([700.0,y],size).is_none());
    }
    #[test]
    fn compact_consumes_input_and_rolls_back_active_slider() {
        let values = PanelValues::default();
        let full = (420, 240);
        let mut p = Panel::default();
        p.toggle();
        let focus = Focus::Control(Control::Exposure);
        p.reveal(focus, full);
        let row = p.items().into_iter().find(|i| i.focus == focus).unwrap();
        let y = viewport(full).y + row.top - p.current_scroll(full) + 8.0;
        assert_eq!(p.pointer_down([100.0, y], full, &values).1.unwrap().control, Control::Exposure);
        assert_eq!(p.reflow((420, 78)), Some(PanelEdit::scalar(Control::Exposure, values.exposure)));
        assert!(!p.is_dragging());
        for size in [(420,48),(420,78),(58,240),(259,180)] {
            assert!(p.contains([1.0,1.0],size));
            assert_eq!(p.pointer_down([1.0,1.0],size,&values),(true,None));
            assert_eq!(p.key(PanelKey::Activate,false,&values,size),None);
            assert_eq!(p.key(PanelKey::Tab,false,&values,size),None);
            assert!(p.scroll_at(100.0,[1.0,1.0],size));
            let draw=p.draw(size,&values,false);
            let texts: Vec<_>=draw.commands.iter().filter_map(|c| if let DrawCommand::Text{text,..}=c {Some(text.as_str())} else {None}).collect();
            assert_eq!(texts,vec!["请放大窗口调参"]);
        }
        p.reflow(full);
        assert_eq!(p.focus, Some(focus));
        assert!(p.focus_visible(focus, full));
    }

    #[test]
    fn retired_control_ids_remain_compatible_but_have_no_focus_or_hit_rows() {
        use Control::*;
        let retired = [CurveBrightnessRamp, CurveWidthRamp, CurveSaturationRamp,
            ParticleBrightnessRamp, ParticleSizeRamp, ParticleSaturationRamp,
            CurveBrightness, CurveWidth, CurveSaturation, ParticleBrightness, ParticleSize, ParticleSaturation];
        let mut panel = Panel::default(); panel.toggle();
        for (control, ordinal) in retired.into_iter().zip([0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 11, 12]) {
            assert_eq!(control as u32, ordinal);
            assert_eq!(Control::from_key(control.key()), Some(control));
            assert!(crate::appearance::supported(0, control));
            for category in CATEGORIES {
                panel.change_category(category);
                assert!(panel.items().iter().all(|item| item.focus != Focus::Control(control)));
            }
        }
    }
}

#[cfg(test)]
mod numeric_tests {
    use super::*;
    #[test]
    fn screenshot_defaults_are_explicit() {
        assert_eq!(PanelValues::default(), PanelValues {
            ramps: RampSet::default(), paused: false, curve_brightness: 1.0, curve_width: 1.0, curve_saturation: 1.0,
            particle_brightness: 1.0, particle_size: 1.0, particle_saturation: 1.0, motion_speed: 1.0,
            anti_alias: true, aa_strength: 0.75, aa_threshold: 0.0625, aa_radius: 1.0,
            glass: true, glass_edge_width: 0.005, glass_color: [1.0; 3],
            glass_opacity: 0.0, reflection_strength: 0.4, reflection_roughness: 0.1,
            background_blur: 0.0, glass_dispersion: 0.5, exposure: 0.0, sharpen: 2.0,
            light_exposure: 0.0, light_attenuation: 0.0, reflection_exposure: 0.0, reflection_attenuation: 0.0,
            ui_brightness: 1.0, ui_color: [1.0; 3], glass_brightness: 1.0,
            ui_lights: true, glass_reflections: true, blur_quality: 2, target_index: 0, override_mask: 0,
        });
    }
    #[test]
    fn render_tab_click_and_focus_expose_only_active_controls() {
        use Control::*;
        let values = PanelValues::default();
        let size = (800, 800);
        let mut p = Panel::default(); p.toggle();
        let pane = panel_rect(size);
        let glass = category_rect(Category::Glass, size);
        assert_eq!(p.pointer_down([glass.x + 4.0, header_height(size) - 4.0], size, &values), (true, None));
        assert_eq!(p.category, Category::Glass);
        assert_eq!(p.pointer_down([pane.x + pane.width - 4.0, header_height(size) - 4.0], size, &values), (true, None));
        assert_eq!(p.focus, Some(Focus::Category(Category::Render)));
        let controls: Vec<_> = p.items().iter().filter_map(|item| match item.focus {
            Focus::Control(c) => Some(c), _ => None,
        }).collect();
        assert_eq!(controls, [Target, Exposure, UiBrightness, LightExposure, LightAttenuation, UiRed, UiGreen, UiBlue, Sharpen, AntiAlias,
            AaStrength, AaThreshold, AaRadius, UiLights, GlassReflections, BlurQuality]);
    }
    #[test]
    fn global_effects_toggle_by_click_and_keyboard() {
        use Control::*;
        let size = (800, 1000);
        let mut values = PanelValues::default();
        let mut p = Panel::default();
        p.toggle();
        let view = p.list_viewport(size);
        for (control, other) in [(UiLights, GlassReflections), (GlassReflections, UiLights)] {
            let focus = Focus::Control(control);
            let row = p.items().into_iter().find(|item| item.focus == focus).unwrap();
            let pos = [view.x + 20.0, view.y + row.top + 8.0];
            let (hit, edit) = p.pointer_down(pos, size, &values);
            assert!(hit && !p.is_dragging());
            assert_eq!(p.focus, Some(focus));
            let edit = edit.unwrap();
            assert_eq!(edit, PanelEdit::scalar(control, 0.0));
            values.set_appearance(edit.control, edit.value);
            assert_eq!((values.get(control), values.get(other)), (0.0, 1.0));

            let edit = p.key(PanelKey::Activate, false, &values, size).unwrap();
            assert_eq!(edit, PanelEdit::scalar(control, 1.0));
            values.set_appearance(edit.control, edit.value);
            assert_eq!((values.get(control), values.get(other)), (1.0, 1.0));
        }

        values.target_index = 1;
        assert_eq!(p.key(PanelKey::Activate, false, &values, size), None);
        assert!(p.items().iter().all(|item| !matches!(item.focus, Focus::Control(UiLights | GlassReflections))));
    }
    #[test]
    fn blur_quality_is_discrete_global_and_resettable() {
        let size = (800, 1000);
        let mut p = Panel::default(); p.toggle();
        let values = PanelValues::default();
        p.focus = Some(Focus::Control(Control::BlurQuality));
        assert_eq!(p.key(PanelKey::Right, false, &values, size), Some(PanelEdit::scalar(Control::BlurQuality, 3.0)));
        assert_eq!(p.key(PanelKey::Delete, false, &values, size), Some(PanelEdit::inherit(Control::BlurQuality)));
        for i in 0..=100 {
            let value = from_fraction(Control::BlurQuality, i as f32 / 100.0).unwrap();
            assert!(matches!(value, 1.0 | 2.0 | 3.0));
        }
        p.target_index = 1;
        assert!(p.items().iter().all(|item| item.focus != Focus::Control(Control::BlurQuality)));
    }
    #[test]
    fn light_controls_share_exposure_section_and_restore_inheritance() {
        let exposure_range = range(Control::Exposure).unwrap();
        assert_eq!((exposure_range.min, exposure_range.max, exposure_range.step), (-6.0, 6.0, 0.1));
        let size = (800, 1000);
        let mut p = Panel::default(); p.toggle();
        for (control, min, max, step) in [
            (Control::LightExposure, -50.0, 50.0, 0.1),
            (Control::LightAttenuation, -50.0, 50.0, 0.05),
        ] {
            assert!(sections(Category::Render)[0].controls.contains(&control));
            let r = range(control).unwrap();
            assert_eq!((r.min, r.max, r.step), (min, max, step));
            for target_index in [0, 2, 5] {
                let values = PanelValues { target_index, ..PanelValues::default() };
                p.set_target(target_index);
                p.focus = Some(Focus::Control(control));
                p.reveal(p.focus.unwrap(), size);
                assert_eq!(p.key(PanelKey::Home, false, &values, size), Some(PanelEdit::scalar(control, -50.0)));
                assert_eq!(p.key(PanelKey::End, false, &values, size), Some(PanelEdit::scalar(control, 50.0)));
                assert_eq!(p.key(PanelKey::Delete, false, &values, size), Some(PanelEdit::inherit(control)));
            }
            p.set_target(1);
            assert!(p.items().iter().all(|item| item.focus != Focus::Control(control)));
        }
    }
    #[test]
    fn reflection_controls_share_glass_scope_geometry_and_inheritance() {
        use Control::*;
        let size = (800, 1000);
        let mut p = Panel::default(); p.toggle(); p.change_category(Category::Glass);
        let controls: Vec<_> = p.items().iter().filter_map(|item| match item.focus {
            Focus::Control(c) => Some(c), _ => None,
        }).collect();
        assert_eq!(controls, [Target, Glass, EdgeWidth, GlassRed, GlassGreen, GlassBlue, Opacity,
            GlassBrightness, GlassDispersion, ReflectionStrength, ReflectionRoughness,
            ReflectionExposure, ReflectionAttenuation, BackgroundBlur]);
        assert_eq!(label(ReflectionExposure), "反光曝光(EV)");
        assert_eq!(label(ReflectionAttenuation), "反光衰减");
        for (control, step) in [(ReflectionExposure, 0.1), (ReflectionAttenuation, 0.05)] {
            assert!(sections(Category::Glass)[1].controls.contains(&control));
            let r = range(control).unwrap();
            assert_eq!((r.min, r.max, r.step), (-50.0, 50.0, step));
            for target_index in 0..=4 {
                let values = PanelValues { target_index, ..PanelValues::default() };
                p.set_target(target_index);
                p.focus = Some(Focus::Control(control));
                p.reveal(p.focus.unwrap(), size);
                assert_eq!(p.key(PanelKey::Home, false, &values, size), Some(PanelEdit::scalar(control, -50.0)));
                assert_eq!(p.key(PanelKey::End, false, &values, size), Some(PanelEdit::scalar(control, 50.0)));
                assert_eq!(p.key(PanelKey::Delete, false, &values, size), Some(PanelEdit::inherit(control)));
                let row = p.items().into_iter().find(|item| item.focus == Focus::Control(control)).unwrap();
                let point = [700.0, p.list_viewport(size).y + row.top - p.current_scroll(size) + 8.0];
                assert_eq!(p.pointer_down(point, size, &values).1.unwrap().control, control);
                assert_eq!(p.cancel_drag(), Some(PanelEdit::inherit(control)));
            }
            p.set_target(5);
            assert!(p.items().iter().all(|item| item.focus != Focus::Control(control)));
        }
    }
    #[test]
    fn compact_viewport_keeps_control_space() {
        for h in [1, 48, 78, 120, 240] { let v = viewport((420, h)); assert!(v.height > 0.0); assert!(v.y + v.height <= h as f32); }
    }
    #[test]
    fn optical_and_color_ranges_are_bounded() {
        assert_eq!(from_fraction(Control::ReflectionStrength, -1.0), Some(0.0));
        assert_eq!(from_fraction(Control::ReflectionStrength, 2.0), Some(4.0));
        assert_eq!(from_fraction(Control::EdgeWidth, f32::NAN), None);
        for (c, min, max) in [(Control::EdgeWidth, 0.004, 0.070), (Control::GlassRed, 0.0, 1.0), (Control::GlassGreen, 0.0, 1.0), (Control::GlassBlue, 0.0, 1.0), (Control::UiRed, 0.0, 1.0), (Control::UiGreen, 0.0, 1.0), (Control::UiBlue, 0.0, 1.0)] {
            let r = range(c).unwrap();
            assert_eq!((r.min, r.max), (min, max));
            for i in 0..=100 {
                let v = from_fraction(c, i as f32 / 100.0).unwrap();
                assert!((min..=max).contains(&v));
                assert!(((v - min) / r.step - ((v - min) / r.step).round()).abs() < 0.001);
            }
        }
    }
    #[test]
    fn scene_and_aa_ranges_and_toggle() {
        for (c, min, max, step) in [
            (Control::MotionSpeed, 0.0, 3.0, 0.05),
            (Control::AaStrength, 0.0, 1.0, 0.05), (Control::AaThreshold, 0.01, 0.25, 0.005),
            (Control::AaRadius, 0.5, 2.0, 0.1),
        ] {
            let r = range(c).unwrap();
            assert_eq!((r.min, r.max, r.step), (min, max, step));
        }
        let mut p = Panel::default(); p.toggle();
        let values = PanelValues::default(); let size = (500, 180);
        p.change_category(crate::panel_layout::category_for(Control::AntiAlias));
        p.focus = Some(Focus::Control(Control::AntiAlias));
        p.reveal(p.focus.unwrap(), size);
        assert_eq!(p.key(PanelKey::Activate, false, &values, size), Some(PanelEdit::scalar(Control::AntiAlias, 0.0)));
    }
    #[test]
    fn new_sliders_are_bounded_keyboard_accessible_and_cancel_exactly() {
        let values = PanelValues { motion_speed: 1.111, aa_threshold: 0.0625, aa_strength: 0.723, glass_edge_width: 0.0203, glass_color: [0.123, 0.234, 0.345], glass_opacity: 0.123, sharpen: 0.373, override_mask: persistent_controls().iter().filter(|c| c.has_sparse_default()).fold(0, |mask, c| mask | c.bit()), ..PanelValues::default() };
        let size = (800, 1400);
        for &c in persistent_controls().iter().filter(|&&c| slider(c)) {
            let r = range(c).unwrap();
            assert_eq!(from_fraction(c, f32::NAN), None);
            assert_eq!(from_fraction(c, f32::INFINITY), None);
            assert_eq!(from_fraction(c, -1.0), Some(r.min));
            assert_eq!(from_fraction(c, 2.0), Some(r.max));
            assert!(fraction(c, f32::NAN).is_finite());
            let mut p = Panel::default(); p.toggle();
            p.change_category(crate::panel_layout::category_for(c));
            p.focus = Some(Focus::Control(c));
            p.reveal(Focus::Control(c), size);
            assert_eq!(p.key(PanelKey::Home, false, &values, size), Some(PanelEdit::scalar(c, r.min)));
            assert_eq!(p.key(PanelKey::End, false, &values, size), Some(PanelEdit::scalar(c, r.max)));
            let stepped = p.key(PanelKey::Right, false, &values, size).unwrap().value;
            assert!((stepped - r.constrain(r.constrain(value(c, &values)).unwrap() + r.step).unwrap()).abs() < 1e-6);
            let item = p.items().into_iter().find(|item| item.focus == Focus::Control(c)).unwrap();
            let y = p.list_viewport(size).y + item.top - p.current_scroll(size) + 10.0;
            let (_, edit) = p.pointer_down([700.0, y], size, &values);
            assert_eq!(edit.unwrap().control, c);
            assert_eq!(p.cancel_drag(), Some(PanelEdit::scalar(c, value(c, &values))));
            assert!(p.pointer_up([500.0, 100.0], size).is_none());
        }
    }
}
