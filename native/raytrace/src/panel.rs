//! Instance-local F12 panel model. Rendering and event ownership stay with the host.
use pion_ui::{ValueRange, ScalarRamp, scroll::SmoothScroll};
use crate::ramps::{RampSet, RampTarget};
use crate::ramp_editor::RampEditor;
use crate::panel_layout::{Category, CATEGORIES, SECTION_COUNT, sections};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control { CurveBrightnessRamp, CurveWidthRamp, CurveSaturationRamp, ParticleBrightnessRamp, ParticleSizeRamp, ParticleSaturationRamp, GlowRamp, Paused, CurveBrightness, CurveWidth, CurveSaturation, ParticleBrightness, ParticleSize, ParticleSaturation, MotionSpeed, AntiAlias, AaSamples, AaStrength, AaThreshold, AaRadius, Glass, EdgeWidth, GlassRed, GlassGreen, GlassBlue, Opacity, ReflectionStrength, ReflectionRoughness, BackgroundBlur, Bloom, Denoise, Exposure, Sharpen, GlassSamples, Roulette, RouletteStart, RouletteVariance, Resample, Defaults }
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelValues {
    pub ramps: RampSet,
    pub paused: bool, pub curve_brightness: f32, pub curve_width: f32, pub curve_saturation: f32,
    pub particle_brightness: f32, pub particle_size: f32, pub particle_saturation: f32, pub motion_speed: f32,
    pub anti_alias: bool, pub aa_samples: u32, pub aa_strength: f32, pub aa_threshold: f32, pub aa_radius: f32,
    pub glass: bool, pub reflection_strength: f32, pub reflection_roughness: f32,
    pub background_blur: f32, pub bloom: bool, pub denoise: bool, pub exposure: f32,
    pub glass_samples: u32, pub roulette: bool, pub roulette_start: u32, pub roulette_variance: f32,
    pub glass_edge_width: f32, pub glass_color: [f32; 3], pub glass_opacity: f32, pub sharpen: f32,
}
impl Default for PanelValues {
    fn default() -> Self { Self { ramps: RampSet::default(), paused: false, curve_brightness: 1.0, curve_width: 1.0, curve_saturation: 1.0, particle_brightness: 1.0, particle_size: 1.0, particle_saturation: 1.0, motion_speed: 1.0, anti_alias: true, aa_samples: 8, aa_strength: 0.75, aa_threshold: 0.0625, aa_radius: 1.0, glass: true, reflection_strength: 0.04, reflection_roughness: 0.0, background_blur: 0.0, bloom: false, denoise: false, exposure: 0.0, glass_samples: crate::quality::TraceQuality::default().glass_samples(), roulette: true, roulette_start: 1, roulette_variance: 0.0, glass_edge_width: crate::scene::GLASS_EDGE_WIDTH_DEFAULT, glass_color: [1.0; 3], glass_opacity: 0.0, sharpen: 2.0 } }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelEdit { pub control: Control, pub value: f32, pub ramp: Option<ScalarRamp> }
impl PanelEdit {
    pub fn scalar(control: Control, value: f32) -> Self { Self { control, value, ramp: None } }
    pub fn ramp(control: Control, curve: ScalarRamp) -> Self { Self { control, value: 0.0, ramp: Some(curve) } }
}
impl Control {
    pub fn ramp_target(self) -> Option<RampTarget> { Some(match self {
        Self::CurveBrightnessRamp => RampTarget::CurveBrightness, Self::CurveWidthRamp => RampTarget::CurveWidth,
        Self::CurveSaturationRamp => RampTarget::CurveSaturation, Self::ParticleBrightnessRamp => RampTarget::ParticleBrightness,
        Self::ParticleSizeRamp => RampTarget::ParticleSize, Self::ParticleSaturationRamp => RampTarget::ParticleSaturation,
        Self::GlowRamp => RampTarget::Glow, _ => return None,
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
const CONTROLS: &[Control] = &[Control::Paused, Control::MotionSpeed, Control::CurveBrightness, Control::CurveWidth, Control::CurveSaturation, Control::ParticleBrightness, Control::ParticleSize, Control::ParticleSaturation, Control::CurveBrightnessRamp, Control::CurveWidthRamp, Control::CurveSaturationRamp, Control::ParticleBrightnessRamp, Control::ParticleSizeRamp, Control::ParticleSaturationRamp, Control::GlowRamp, Control::Glass, Control::EdgeWidth, Control::GlassRed, Control::GlassGreen, Control::GlassBlue, Control::Opacity, Control::ReflectionStrength, Control::ReflectionRoughness, Control::BackgroundBlur, Control::Bloom, Control::Denoise, Control::Exposure, Control::Sharpen, Control::AntiAlias, Control::AaSamples, Control::AaStrength, Control::AaThreshold, Control::AaRadius, Control::GlassSamples, Control::Roulette, Control::RouletteStart, Control::RouletteVariance, Control::Resample, Control::Defaults];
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
    let i = category.index(); let w = p.width / 3.0; let row = (h - title) / 2.0;
    Rect { x: p.x + (i % 3) as f32 * w, y: title + (i / 3) as f32 * row, width: w, height: row }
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
fn range(c: Control) -> Option<ValueRange> {
    let (min, max, step) = match c {
        Control::CurveBrightness => (0.0, 4.0, 0.05),
        Control::CurveWidth | Control::ParticleSize => (0.25, 4.0, 0.05),
        Control::CurveSaturation | Control::ParticleSaturation => (0.0, 2.0, 0.05),
        Control::ParticleBrightness => (0.0, 6.0, 0.05),
        Control::MotionSpeed => (0.0, 3.0, 0.05),
        Control::AaSamples => (1.0, 16.0, 1.0),
        Control::AaStrength => (0.0, 1.0, 0.05),
        Control::AaThreshold => (0.01, 0.25, 0.005),
        Control::AaRadius => (0.5, 2.0, 0.1),
        Control::EdgeWidth => (0.004, 0.070, 0.001),
        Control::GlassRed | Control::GlassGreen | Control::GlassBlue => (0.0, 1.0, 1.0 / 255.0),
        Control::GlassSamples => (1.0, 512.0, 1.0),
        Control::RouletteStart => (1.0, 12.0, 1.0),
        Control::Opacity => (0.0, 1.0, 0.01),
        Control::Sharpen => (0.0, 10.0, 0.05),
        Control::ReflectionStrength => (0.04, 0.40, 0.01),
        Control::ReflectionRoughness => (0.0, 0.35, 0.01),
        Control::BackgroundBlur => (0.0, 1.0, 0.01),
        Control::RouletteVariance => (0.0, 1.0, 0.05),
        Control::Exposure => (-6.0, 6.0, 0.1),
        _ => return None,
    }; Some(ValueRange { min, max, step })
}
fn slider(c: Control) -> bool { range(c).is_some() }
fn label(c: Control) -> &'static str { match c {
    Control::Paused => "暂停", Control::MotionSpeed => "运动速度",
    Control::CurveBrightness => "曲线亮度倍率", Control::CurveWidth => "曲线宽度倍率", Control::CurveSaturation => "曲线饱和度倍率",
    Control::ParticleBrightness => "粒子亮度倍率", Control::ParticleSize => "粒子大小倍率", Control::ParticleSaturation => "粒子饱和度倍率",
    Control::CurveBrightnessRamp => "曲线亮度 Ramp", Control::CurveWidthRamp => "曲线宽度 Ramp", Control::CurveSaturationRamp => "曲线饱和度 Ramp",
    Control::ParticleBrightnessRamp => "粒子亮度 Ramp", Control::ParticleSizeRamp => "粒子大小 Ramp", Control::ParticleSaturationRamp => "粒子饱和度 Ramp", Control::GlowRamp => "辉光 Ramp",
    Control::AntiAlias => "边缘抗锯齿", Control::AaSamples => "玻璃累积步进", Control::AaStrength => "AA 强度",
    Control::AaThreshold => "AA 阈值", Control::AaRadius => "AA 半径",
    Control::Glass => "玻璃", Control::EdgeWidth => "反射边宽",
    Control::GlassRed => "玻璃颜色 R", Control::GlassGreen => "玻璃颜色 G", Control::GlassBlue => "玻璃颜色 B",
    Control::Opacity => "玻璃不透明度", Control::Sharpen => "锐化", Control::ReflectionStrength => "反射强度",
    Control::ReflectionRoughness => "反射粗糙度", Control::BackgroundBlur => "毛玻璃粗糙度",
    Control::Bloom => "Bloom", Control::Denoise => "降噪", Control::Exposure => "曝光",
    Control::GlassSamples => "玻璃采样/帧", Control::Roulette => "俄罗斯轮盘赌",
    Control::RouletteStart => "RR 起始反弹", Control::RouletteVariance => "RR 方差抑制", Control::Resample => "重新采样", Control::Defaults => "恢复默认",
} }
fn value(c: Control, v: &PanelValues) -> f32 { match c {
    Control::CurveBrightnessRamp | Control::CurveWidthRamp | Control::CurveSaturationRamp | Control::ParticleBrightnessRamp | Control::ParticleSizeRamp | Control::ParticleSaturationRamp | Control::GlowRamp => 0.0,
    Control::Paused => v.paused as u8 as f32, Control::MotionSpeed => v.motion_speed,
    Control::CurveBrightness => v.curve_brightness, Control::CurveWidth => v.curve_width, Control::CurveSaturation => v.curve_saturation,
    Control::ParticleBrightness => v.particle_brightness, Control::ParticleSize => v.particle_size, Control::ParticleSaturation => v.particle_saturation,
    Control::AntiAlias => v.anti_alias as u8 as f32, Control::AaSamples => v.aa_samples as f32,
    Control::AaStrength => v.aa_strength, Control::AaThreshold => v.aa_threshold, Control::AaRadius => v.aa_radius,
    Control::Glass => v.glass as u8 as f32,
    Control::EdgeWidth => v.glass_edge_width, Control::GlassRed => v.glass_color[0],
    Control::GlassGreen => v.glass_color[1], Control::GlassBlue => v.glass_color[2],
    Control::Opacity => v.glass_opacity, Control::Sharpen => v.sharpen,
    Control::ReflectionStrength => v.reflection_strength, Control::ReflectionRoughness => v.reflection_roughness,
    Control::BackgroundBlur => v.background_blur, Control::Bloom => v.bloom as u8 as f32,
    Control::Denoise => v.denoise as u8 as f32, Control::Exposure => v.exposure,
    Control::GlassSamples => v.glass_samples as f32, Control::Roulette => v.roulette as u8 as f32,
    Control::RouletteStart => v.roulette_start as f32, Control::RouletteVariance => v.roulette_variance, Control::Resample | Control::Defaults => 0.0,
} }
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
struct Drag { control: Control, before: f32, last: f32 }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus { Category(Category), Section(usize), Control(Control) }
#[derive(Clone, Copy)]
struct Item { focus: Focus, top: f32, height: f32 }
pub struct Panel { open: bool, focus: Option<Focus>, category: Category, scroll: [SmoothScroll; 6], collapsed: [bool; SECTION_COUNT], drag: Option<Drag>, editor: RampEditor }
impl Default for Panel {
    fn default() -> Self { Self { open: false, focus: None, category: Category::Render, scroll: std::array::from_fn(|_| SmoothScroll::default()), collapsed: [false; SECTION_COUNT], drag: None, editor: RampEditor::default() } }
}
impl Panel {
    pub fn is_open(&self) -> bool { self.open }
    pub fn toggle(&mut self) -> Option<PanelEdit> {
        let edit = self.cancel_drag(); self.open = !self.open; self.focus = None; edit
    }
    pub fn cancel_drag(&mut self) -> Option<PanelEdit> {
        self.cancel_scrolling();
        self.editor.cancel().or_else(|| self.drag.take().map(|d| PanelEdit::scalar(d.control, d.before)))
    }
    pub fn is_dragging(&self) -> bool { self.drag.is_some() || self.editor.is_dragging() }
    /// Cancel the active transaction and reconcile focus after a surface size change.
    pub fn reflow(&mut self, size: (u32, u32)) -> Option<PanelEdit> {
        let rollback = self.cancel_drag();
        if !compact(size) {
            if matches!(self.focus, Some(Focus::Section(_) | Focus::Control(_))) && !self.items().iter().any(|item| Some(item.focus) == self.focus) { self.focus = None; }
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
        if self.open && compact(size) { return (true, self.cancel_drag()); }
        if self.is_dragging() { return (true, None); }
        if !self.contains(position, size) { return (false, None); }
        if let Some(category) = category_at(position, size) {
            self.focus = Some(Focus::Category(category));
            return (true, self.change_category(category));
        }
        if self.editor.contains(position, size) {
            self.focus = self.editor.control().map(Focus::Control);
            let target = self.editor.control();
            let edit = self.editor.pointer_down(position, size, values);
            if self.editor.control().is_none() { if let Some(c) = target { self.reveal(Focus::Control(c), size); } }
            return (true, edit);
        }
        let view = self.list_viewport(size);
        if !view.has(position) { return (true, None); }
        let y = position[1] - view.y + self.current_scroll(size);
        let Some(item) = self.items().into_iter().find(|item| y >= item.top && y < item.top + item.height) else { return (true, None); };
        self.focus = Some(item.focus);
        let c = match item.focus {
            Focus::Section(id) => return (true, self.toggle_section(id)),
            Focus::Control(c) => c,
            Focus::Category(_) => return (true, None),
        };
        if c.ramp_target().is_some() { self.editor.select(c, values); self.reveal(Focus::Control(c), size); return (true, None); }
        let before = value(c, values);
        if slider(c) {
            let (x, w) = track(size);
            let Some(next) = from_fraction(c, (position[0] - x) / w) else { return (true, None); };
            let r = range(c).expect("slider range");
            let before = if before.is_finite() && (r.min..=r.max).contains(&before) { before } else { next };
            self.drag = Some(Drag { control: c, before, last: next });
            (true, Some(PanelEdit::scalar(c, next)))
        } else {
            let next = match c { Control::Resample | Control::Defaults => 0.0, _ => if before > 0.5 { 0.0 } else { 1.0 } };
            (true, Some(PanelEdit::scalar(c, next)))
        }
    }
    pub fn pointer_move(&mut self, position: [f32; 2], size: (u32, u32)) -> Option<PanelEdit> {
        if compact(size) { return self.cancel_drag(); }
        if self.editor.is_dragging() { return self.editor.pointer_move(position, size); }
        let drag = self.drag.as_mut()?;
        let (x, width) = track(size);
        let next = from_fraction(drag.control, (position[0] - x) / width)?;
        if next == drag.last { return None; }
        drag.last = next;
        Some(PanelEdit::scalar(drag.control, next))
    }
    pub fn pointer_up(&mut self, position: [f32; 2], size: (u32, u32)) -> Option<PanelEdit> {
        if compact(size) { return self.cancel_drag(); }
        if self.editor.is_dragging() { return self.editor.pointer_up(position, size); }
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
        if !delta.is_finite() { return false; }
        if self.editor.contains(position, size) {
            if !self.is_dragging() { self.editor.scroll_smooth(delta,size,precise); }
            return true;
        }
        if !self.is_dragging() { self.sync_scroll_bounds(size); self.scroll[self.category.index()].scroll_by(f64::from(delta), precise); }
        true
    }
    fn sync_scroll_bounds(&mut self, size: (u32,u32)) {
        let max = f64::from(self.max_scroll(size));
        self.scroll[self.category.index()].set_bounds(0.0, max);
    }
    pub fn cancel_scrolling(&mut self) -> bool {
        let mut active = self.editor.cancel_scrolling();
        for scroll in &mut self.scroll { active |= scroll.cancel(); }
        active
    }
    pub fn scroll_animating(&self) -> bool {
        self.open && (self.scroll[self.category.index()].is_animating() || self.editor.scroll_animating())
    }
    pub fn advance_scroll(&mut self, dt: f64, size: (u32,u32), animate: bool) -> bool {
        if !self.open || compact(size) || self.is_dragging() { self.cancel_scrolling(); return false; }
        self.sync_scroll_bounds(size);
        self.scroll[self.category.index()].advance(dt, animate) | self.editor.advance_scroll(dt, size, animate)
    }
    fn list_viewport(&self, size: (u32, u32)) -> Rect {
        let mut view = viewport(size);
        let height = self.editor.height(size);
        view.y += height; view.height = (view.height - height).max(0.0); view
    }
    fn items(&self) -> Vec<Item> {
        let mut items = Vec::new(); let mut top = 0.0;
        for section in sections(self.category) {
            items.push(Item { focus: Focus::Section(section.id), top, height: SECTION_ROW }); top += SECTION_ROW;
            if !self.collapsed[section.id] {
                for &c in section.controls {
                    let height = if slider(c) { ROW } else { SHORT_ROW };
                    items.push(Item { focus: Focus::Control(c), top, height }); top += height;
                }
            }
        }
        items
    }
    fn max_scroll(&self, size: (u32, u32)) -> f32 {
        let total = self.items().last().map_or(0.0, |i| i.top + i.height);
        (total - self.list_viewport(size).height).max(0.0)
    }
    fn current_scroll(&self, size: (u32,u32)) -> f32 { (self.scroll[self.category.index()].position() as f32).clamp(0.0, self.max_scroll(size)) }
    fn reveal(&mut self, focus: Focus, size: (u32, u32)) {
        let Some(item) = self.items().into_iter().find(|i| i.focus == focus) else { return; };
        let height = self.list_viewport(size).height; let i = self.category.index();
        let mut scroll = self.current_scroll(size);
        if item.top < scroll { scroll = item.top; }
        if item.top + item.height > scroll + height { scroll = item.top + item.height - height; }
        self.sync_scroll_bounds(size);
        self.scroll[i].jump_to(f64::from(scroll));
    }
    fn change_category(&mut self, category: Category) -> Option<PanelEdit> {
        self.focus = Some(Focus::Category(category));
        if self.category == category { return None; }
        let rollback = self.cancel_drag().or_else(|| self.editor.close());
        self.editor.close();
        self.category = category; rollback
    }
    fn toggle_section(&mut self, id: usize) -> Option<PanelEdit> {
        let rollback = self.cancel_drag();
        if !self.collapsed[id] {
            if let Some(section) = sections(self.category).iter().find(|s| s.id == id) {
                if self.editor.control().is_some_and(|c| section.controls.contains(&c)) { self.editor.close(); }
                if matches!(self.focus, Some(Focus::Control(c)) if section.controls.contains(&c)) { self.focus = Some(Focus::Section(id)); }
            }
        }
        self.collapsed[id] = !self.collapsed[id]; rollback
    }
    pub fn key(&mut self, key: PanelKey, shift: bool, values: &PanelValues, size: (u32, u32)) -> Option<PanelEdit> {
        if !self.open { return None; }
        if compact(size) { return self.cancel_drag(); }
        self.cancel_scrolling();
        if matches!(key, PanelKey::Tab) {
            let rollback = self.cancel_drag();
            let mut order: Vec<Focus> = CATEGORIES.iter().copied().map(Focus::Category).collect();
            order.extend(self.items().iter().map(|i| i.focus));
            let index = self.focus.and_then(|f| order.iter().position(|&x| x == f));
            let next = match (index, shift) { (None, false) => 0, (None, true) => order.len()-1, (Some(i), false) => (i+1)%order.len(), (Some(i), true) => (i+order.len()-1)%order.len() };
            self.focus = Some(order[next]); self.reveal(order[next], size); return rollback;
        }
        if self.is_dragging() { return None; }
        let c = match self.focus? {
            Focus::Category(category) => { if matches!(key, PanelKey::Activate) { return self.change_category(category); } return None; },
            Focus::Section(id) => { if matches!(key, PanelKey::Activate) { return self.toggle_section(id); } return None; },
            Focus::Control(c) => c,
        };
        if !self.items().iter().any(|item| item.focus == Focus::Control(c)) { return None; }
        if c.ramp_target().is_some() {
            if self.editor.control() != Some(c) {
                if matches!(key, PanelKey::Activate) { self.editor.select(c, values); self.reveal(Focus::Control(c), size); }
                return None;
            }
            return self.editor.key(key, shift, values, size);
        }
        let current = value(c, values);
        let next = if slider(c) {
            let r = range(c)?;
            let current = r.constrain(current)?;
            r.constrain(match key { PanelKey::Left => current-r.step, PanelKey::Right => current+r.step, PanelKey::Home => r.min, PanelKey::End => r.max, _ => return None })?
        } else {
            if !matches!(key, PanelKey::Activate) { return None; }
            match c { Control::Resample | Control::Defaults => 0.0, _ => if current > 0.5 { 0.0 } else { 1.0 } }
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
        self.editor.draw(&mut out, size, values, forced_colors);
        let scroll = self.current_scroll(size);
        for item in self.items() {
            let y = view.y + item.top - scroll;
            if y + item.height <= view.y || y >= view.y + view.height { continue; }
            let inset = 12.0_f32.min(p.width * 0.25);
            let row = Rect { x: p.x+inset, y: y+2.0, width: (p.width-inset*2.0).max(0.0), height: item.height-4.0 };
            if self.focus == Some(item.focus) {
                for edge in [Rect { height: 1.0, ..row }, Rect { y: row.y+row.height-1.0, height: 1.0, ..row }, Rect { width: 1.0, ..row }, Rect { x: row.x+row.width-1.0, width: 1.0, ..row }] { rect(&mut out, edge, accent, view); }
            }
            let c = match item.focus {
                Focus::Section(id) => {
                    if let Some(section) = sections(self.category).iter().find(|s| s.id == id) {
                        text(&mut out, [p.x+16.0,y+5.0], format!("{}  {}", if self.collapsed[id] { "▸" } else { "▾" }, section.label), accent, 13.0, view);
                    }
                    continue;
                }
                Focus::Control(c) => c,
                Focus::Category(_) => continue,
            };
            text(&mut out, [p.x+20.0, y+4.0], label(c).into(), fg, 14.0, view);
            let v = value(c, values);
            if slider(c) {
                let (x, w) = track(size); let f = fraction(c, v);
                let display = if matches!(c, Control::GlassRed | Control::GlassGreen | Control::GlassBlue) { format!("{:.0}", (v * 255.0).round()) } else if matches!(c, Control::GlassSamples | Control::RouletteStart | Control::AaSamples) { format!("{v:.0}") } else if c == Control::AaThreshold { format!("{v:.4}") } else if matches!(c, Control::EdgeWidth | Control::AaThreshold) { format!("{v:.3}") } else { format!("{v:.2}") };
                text(&mut out, [p.x+(p.width-72.0).max(20.0), y+6.0], display, muted, 13.0, view);
                rect(&mut out, Rect { x, y:y+32.0, width:w, height:3.0 }, muted, view);
                rect(&mut out, Rect { x, y:y+32.0, width:w*f, height:3.0 }, accent, view);
                rect(&mut out, Rect { x:(x+w*f-3.0).clamp(x, x+w-6.0_f32.min(w)), y:y+28.0, width:6.0_f32.min(w), height:11.0 }, accent, view);
            } else if c.ramp_target().is_some() {
                let count = values.ramps.get(c.ramp_target().unwrap()).stops().len();
                text(&mut out, [p.x+(p.width-100.0).max(20.0), y+6.0], format!("{count} 点 · 编辑"), accent, 12.0, view);
            } else if !matches!(c, Control::Resample | Control::Defaults) {
                text(&mut out, [p.x+(p.width-64.0).max(20.0), y+6.0], if v > 0.5 { "开" } else { "关" }.into(), accent, 14.0, view);
            }
        }
        let foot = Rect { x:p.x, y:view.y+view.height, width:p.width, height:(p.height-view.y-view.height).max(0.0) };
        text(&mut out, [p.x+16.0, foot.y+6.0], "仅本实例内存 · 高采样较耗时".into(), muted, 12.0, foot);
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
        p.scroll_smooth_at(20.0,pos,size,true); assert_eq!(p.current_scroll(size),displayed+20.0);
        p.scroll_smooth_at(40.0,pos,size,false); p.toggle(); assert!(!p.scroll_animating());
    }
    use super::*;
    use crate::panel_layout::category_for;

    #[test]
    fn every_control_is_visible_in_its_category_and_tab_order() {
        let mut panel = Panel::default(); panel.toggle();
        let values = PanelValues::default(); let size = (800, 240);
        for category in CATEGORIES {
            panel.change_category(category);
            let items = panel.items();
            let controls: Vec<_> = items.iter().filter_map(|item| match item.focus { Focus::Control(c) => Some(c), _ => None }).collect();
            assert!(controls.iter().all(|&c| category_for(c) == category));
            panel.focus = None;
            let mut seen = Vec::new();
            for _ in 0..CATEGORIES.len() + items.len() {
                panel.key(PanelKey::Tab, false, &values, size);
                seen.push(panel.focus.unwrap());
            }
            for c in controls { assert!(seen.contains(&Focus::Control(c))); }
        }
        for &c in CONTROLS {
            panel.change_category(category_for(c));
            assert!(panel.items().iter().any(|item| item.focus == Focus::Control(c)));
        }
    }
    #[test]
    fn collapse_hides_controls_and_category_scroll_is_independent() {
        let mut panel = Panel::default(); panel.toggle(); let size = (800,180);
        panel.scroll(1000.0,size); let render_scroll = panel.current_scroll(size);
        panel.toggle_section(8);
        assert!(!panel.items().iter().any(|i| i.focus == Focus::Control(Control::GlowRamp)));
        panel.focus = Some(Focus::Section(8));
        panel.key(PanelKey::Tab,false,&PanelValues::default(),size);
        assert_eq!(panel.focus, Some(Focus::Section(9)));
        let navigated_scroll = panel.current_scroll(size);
        assert!(navigated_scroll < render_scroll);
        panel.change_category(Category::Glass); assert_eq!(panel.current_scroll(size),0.0);
        panel.scroll(1000.0,size); panel.change_category(Category::Render);
        panel.toggle_section(8); assert_eq!(panel.current_scroll(size),navigated_scroll);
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
    fn ramp_activation_close_and_navigation_are_explicit() {
        let mut p = Panel::default(); p.toggle();
        let values = PanelValues::default(); let size = (800, 800);
        p.focus = Some(Focus::Control(Control::GlowRamp));
        assert_eq!(p.key(PanelKey::Right, false, &values, size), None);
        assert_eq!(p.editor.control(), None);
        assert_eq!(p.key(PanelKey::Activate, false, &values, size), None);
        assert_eq!(p.editor.control(), Some(Control::GlowRamp));
        assert!(p.key(PanelKey::Activate, false, &values, size).unwrap().ramp.is_some());
        assert_eq!(p.pointer_down([790.0, viewport(size).y + 5.0], size, &values), (true, None));
        assert_eq!(p.focus, Some(Focus::Control(Control::GlowRamp)));
        assert_eq!(p.editor.control(), None);
        assert_eq!(p.key(PanelKey::Right, false, &values, size), None);
        assert_eq!(p.editor.control(), None);
        assert_eq!(p.key(PanelKey::Activate, false, &values, size), None);
        assert_eq!(p.editor.control(), Some(Control::GlowRamp));
    }
    #[test]
    fn collapsing_and_category_change_retire_hidden_control_and_cancel() {
        let mut p = Panel::default(); p.toggle();
        let values = PanelValues::default(); let size = (800, 800);
        p.focus = Some(Focus::Control(Control::GlowRamp));
        p.key(PanelKey::Activate, false, &values, size);
        p.pointer_down([500.0, viewport(size).y + 40.0], size, &values);
        assert!(p.is_dragging());
        assert_eq!(p.toggle_section(8), Some(PanelEdit::ramp(Control::GlowRamp, *values.ramps.get(RampTarget::Glow))));
        assert_eq!(p.focus, Some(Focus::Section(8)));
        assert_eq!(p.editor.control(), None);
        assert_eq!(p.key(PanelKey::Right, false, &values, size), None);
        p.focus = Some(Focus::Control(Control::GlowRamp));
        assert_eq!(p.key(PanelKey::Activate, false, &values, size), None);
        assert_eq!(p.editor.control(), None);
        assert_eq!(p.change_category(Category::Glass), None);
        assert_eq!(p.focus, Some(Focus::Category(Category::Glass)));
        assert_eq!(p.key(PanelKey::Activate, false, &values, size), None);
    }
    #[test]
    fn ramp_capture_tab_rolls_back_and_small_viewport_scroll_is_independent() {
        let mut p = Panel::default(); p.toggle(); let size = (420, 240);
        let values = PanelValues::default();
        p.focus = Some(Focus::Control(Control::GlowRamp));
        p.key(PanelKey::Activate, false, &values, size);
        let list_scroll = p.current_scroll(size);
        p.scroll_at(500.0, [300.0, viewport(size).y + 5.0], size);
        assert_eq!(p.current_scroll(size), list_scroll);
        p.scroll_at(-500.0, [300.0, viewport(size).y + 5.0], size);
        p.pointer_down([300.0, viewport(size).y + 40.0], size, &values);
        assert!(p.is_dragging());
        assert_eq!(p.key(PanelKey::Tab, false, &values, size), Some(PanelEdit::ramp(Control::GlowRamp, *values.ramps.get(RampTarget::Glow))));
        assert!(!p.is_dragging());
        assert_eq!(p.pointer_up([300.0, 100.0], size), None);
        assert!(p.scroll(10000.0, size));
        assert_eq!(p.current_scroll(size), p.max_scroll(size));
    }
    fn assert_focused_visible(panel: &Panel, size: (u32,u32)) {
        let item = panel.items().into_iter().find(|i| Some(i.focus) == panel.focus).unwrap();
        let scroll = panel.current_scroll(size);
        assert!(item.top >= scroll - 0.001 && item.top + item.height <= scroll + panel.list_viewport(size).height + 0.001);
    }
    #[test]
    fn ramp_open_close_and_resize_reveal_focused_control() {
        let mut p = Panel::default(); p.toggle(); let values = PanelValues::default(); let size = (420,240);
        p.focus = Some(Focus::Control(Control::GlowRamp)); p.reveal(p.focus.unwrap(),size);
        let item = p.items().into_iter().find(|i| Some(i.focus) == p.focus).unwrap();
        let y = p.list_viewport(size).y + item.top - p.current_scroll(size) + 5.0;
        assert_eq!(p.pointer_down([100.0,y],size,&values),(true,None));
        assert_focused_visible(&p,size);
        p.scroll(10000.0,size);
        assert_eq!(p.pointer_down([410.0,viewport(size).y+5.0],size,&values),(true,None));
        assert_focused_visible(&p,size);
        p.key(PanelKey::Activate,false,&values,size);
        assert_focused_visible(&p,size);
        p.reflow((500,180)); assert_focused_visible(&p,(500,180));
        p.scroll(10000.0,(500,180)); let scroll = p.current_scroll((500,180));
        p.draw((500,180),&values,false); assert_eq!(p.current_scroll((500,180)),scroll);
    }
    #[test]
    fn compact_consumes_input_and_restores_state_on_reflow() {
        let mut p=Panel::default(); p.toggle(); let values=PanelValues::default(); let full=(420,240);
        p.focus=Some(Focus::Control(Control::GlowRamp)); p.key(PanelKey::Activate,false,&values,full);
        p.pointer_down([100.0,viewport(full).y+40.0],full,&values);
        assert!(p.is_dragging());
        assert_eq!(p.reflow((420,78)),Some(PanelEdit::ramp(Control::GlowRamp,*values.ramps.get(RampTarget::Glow))));
        for size in [(420,48),(420,78),(58,240),(259,180)] {
            assert!(compact(size));
            assert!(p.contains([1.0,1.0],size));
            assert_eq!(p.pointer_down([1.0,1.0],size,&values),(true,None));
            assert_eq!(p.key(PanelKey::Activate,false,&values,size),None);
            assert_eq!(p.key(PanelKey::Tab,false,&values,size),None);
            assert!(p.scroll_at(100.0,[1.0,1.0],size));
            let draw=p.draw(size,&values,false);
            let texts: Vec<_>=draw.commands.iter().filter_map(|c| if let DrawCommand::Text{text,..}=c {Some(text.as_str())} else {None}).collect();
            assert_eq!(texts,vec!["请放大窗口调参"]);
        }
        assert!(!compact(full)); assert!(!compact((500,180)));
        assert_eq!(p.editor.control(),Some(Control::GlowRamp));
        assert_eq!(p.focus,Some(Focus::Control(Control::GlowRamp)));
        p.reflow(full); assert_focused_visible(&p,full);
    }
    #[test]
    fn switching_category_closes_editor_without_changing_ramp() {
        let mut panel = Panel::default(); panel.toggle(); let size = (800,240); let values = PanelValues::default();
        panel.editor.select(Control::GlowRamp,&values);
        let old = *values.ramps.get(RampTarget::Glow);
        assert!(panel.editor.height(size)>0.0);
        assert_eq!(panel.change_category(Category::Curves),None);
        assert_eq!(panel.editor.control(),None);
        assert_eq!(*values.ramps.get(RampTarget::Glow),old);
        assert!(panel.list_viewport(size).height > 0.0);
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
            anti_alias: true, aa_samples: 8, aa_strength: 0.75, aa_threshold: 0.0625, aa_radius: 1.0,
            glass: true, glass_edge_width: 0.005, glass_color: [1.0; 3],
            glass_opacity: 0.0, reflection_strength: 0.04, reflection_roughness: 0.0,
            background_blur: 0.0, bloom: false, denoise: false, exposure: 0.0,
            sharpen: 2.0, glass_samples: 40, roulette: true, roulette_start: 1,
            roulette_variance: 0.0,
        });
    }
    #[test]
    fn compact_viewport_keeps_control_space() {
        for h in [1, 48, 78, 120, 240] { let v = viewport((420, h)); assert!(v.height > 0.0); assert!(v.y + v.height <= h as f32); }
    }
    #[test]
    fn ranges_and_samples_are_bounded() {
        assert_eq!(from_fraction(Control::ReflectionStrength, -1.0), Some(0.04));
        assert_eq!(from_fraction(Control::ReflectionStrength, 2.0), Some(0.40));
        assert_eq!(from_fraction(Control::EdgeWidth, f32::NAN), None);
        for (c, min, max) in [(Control::EdgeWidth, 0.004, 0.070), (Control::GlassRed, 0.0, 1.0), (Control::GlassGreen, 0.0, 1.0), (Control::GlassBlue, 0.0, 1.0), (Control::GlassSamples, 1.0, 512.0), (Control::RouletteStart, 1.0, 12.0)] {
            let r = range(c).unwrap();
            assert_eq!((r.min, r.max), (min, max));
            for i in 0..=100 {
                let v = from_fraction(c, i as f32 / 100.0).unwrap();
                assert!((min..=max).contains(&v));
                assert!(((v - min) / r.step - ((v - min) / r.step).round()).abs() < 0.001);
            }
        }
        assert_eq!(PanelValues::default().glass_samples, 40);
        assert_eq!(from_fraction(Control::GlassSamples, 1.0), Some(512.0));
    }
    #[test]
    fn scene_and_aa_ranges_and_toggle() {
        for (c, min, max, step) in [
            (Control::CurveBrightness, 0.0, 4.0, 0.05), (Control::CurveWidth, 0.25, 4.0, 0.05),
            (Control::CurveSaturation, 0.0, 2.0, 0.05), (Control::ParticleBrightness, 0.0, 6.0, 0.05),
            (Control::ParticleSize, 0.25, 4.0, 0.05), (Control::ParticleSaturation, 0.0, 2.0, 0.05),
            (Control::MotionSpeed, 0.0, 3.0, 0.05), (Control::AaSamples, 1.0, 16.0, 1.0),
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
        assert_eq!(p.key(PanelKey::Activate, false, &values, size), Some(PanelEdit::scalar(Control::AntiAlias, 0.0)));
    }
    #[test]
    fn new_sliders_are_bounded_keyboard_accessible_and_cancel_exactly() {
        let values = PanelValues { curve_brightness: 1.123, particle_size: 1.234, motion_speed: 1.111, aa_threshold: 0.0625, aa_strength: 0.723, glass_edge_width: 0.0203, glass_color: [0.123, 0.234, 0.345], glass_samples: 16, roulette_start: 3, roulette_variance: 0.123, glass_opacity: 0.123, sharpen: 0.373, ..PanelValues::default() };
        let size = (800, 1400);
        for &c in CONTROLS.iter().filter(|&&c| slider(c)) {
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
