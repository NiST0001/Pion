//! Appearance editor: drafts and explicit intents only; Root owns preparation and persistence.
use std::time::Instant;
use gpui::{prelude::*, div, px, rgb, App, Context, ElementId, Entity, EntityInputHandler, EventEmitter, Focusable, Pixels, Render, Window};
use gpui_base::{Button, input::InputState};
use pion_native_dev::p4_models::panel_style;
use pion_ui::animation::ScalarTransition;
use crate::{controls::content_glass::floating, theme::NativePalette, workbench_controls::button};
use super::{WallpaperSettings, WallpaperSource, DEFAULT_DAWN_SEED};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice { Dawn, Svg }

const CHOICES: [(Choice, &str); 2] = [(Choice::Dawn, "黎明海面（程序生成）"), (Choice::Svg, "SVG 背景")];
const APPLY_BUTTON: usize = CHOICES.len();
const RESET_BUTTON: usize = APPLY_BUTTON + 1;
const FONT_BUTTON: usize = RESET_BUTTON + 1;

pub(crate) const DEFAULT_FONT: &str = "$HOME/.local/share/fonts/fusion-pixel-10px-monospaced-zh_hans.ttf";
pub(crate) const DEFAULT_CODE_FONT: &str = "Maple Mono";
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FontTarget { Ui, Code, Emoji }

impl FontTarget {
    pub(crate) fn default_name(self) -> &'static str {
        match self {
            Self::Ui => DEFAULT_FONT,
            Self::Code => DEFAULT_CODE_FONT,
            Self::Emoji => gpui_wgpu::DEFAULT_EMOJI_FAMILY,
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self { Self::Ui => "ui_font", Self::Code => "code_font", Self::Emoji => "emoji_font" }
    }

    pub(crate) fn choice(self, value: &str) -> FontChoice {
        let value = value.trim();
        FontChoice(if value.is_empty() { self.default_name() } else { value }.to_owned(), self)
    }
}

pub(crate) struct FontChoice(pub String, pub FontTarget);

impl FontChoice {
    // GPUI's last-resort font stack has no per-window fallbacks. Resolve its
    // actual primary family first, then apply our emoji preference to that face.
    pub(crate) fn resolved_primary(family: gpui::SharedString, cx: &App) -> gpui::SharedString {
        let system = cx.text_system();
        let id = system.resolve_font(&gpui::font(family.clone()));
        system.get_font_for_id(id).map_or(family, |font| font.family)
    }

    pub(crate) fn primary_family(&self, cx: &App) -> gpui::SharedString {
        let default = if self.1 == FontTarget::Code { "monospace" } else { ".SystemUIFont" };
        Self::resolved_primary(self.resolve(cx).unwrap_or_else(|_| default.into()), cx)
    }

    pub fn resolve(&self, cx: &App) -> Result<gpui::SharedString, String> {
        let system = cx.text_system();
        if !std::path::Path::new(&self.0).is_absolute() {
            return system.all_font_names().into_iter().find(|name| name.eq_ignore_ascii_case(&self.0))
                .map(Into::into).or_else(|| (self.1 == FontTarget::Code && self.0 == DEFAULT_CODE_FONT).then(|| "monospace".into()))
                .ok_or_else(|| "找不到此系统字体".into());
        }
        let bytes = std::fs::read(&self.0).map_err(|e| format!("无法读取字体：{e}"))?;
        let (bytes, family) = gpui_wgpu::font_file_family(bytes);
        let family = family.ok_or("无法识别字体文件")?;
        if self.1 == FontTarget::Emoji {
            let alias = gpui_wgpu::font_file_alias(&bytes);
            system.add_fonts(vec![std::borrow::Cow::Owned(bytes)]).map_err(|e| e.to_string())?;
            return Ok(alias.into());
        }
        if !system.all_font_names().contains(&family) {
            system.add_fonts(vec![std::borrow::Cow::Owned(bytes)]).map_err(|e| e.to_string())?;
        }
        Ok(family.into())
    }
}

fn parse_dawn_seed(raw: &str) -> Result<u32, String> {
    raw.trim().parse().map_err(|_| "方块种子请填写 0–4294967295 范围内的整数".into())
}

pub(crate) struct WallpaperEditor {
    font: Entity<InputState>,
    code_font: Entity<InputState>,
    emoji_font: Entity<InputState>,
    pub(crate) rows: Entity<InputState>,
    svg: Entity<InputState>,
    dawn_seed: Entity<InputState>,
    choice: Choice,
    active: bool,
    status: Option<String>,
    topbar_inset: Pixels,
    embedded: bool,
    palette: NativePalette,
    started: Instant,
    hover: [ScalarTransition; FONT_BUTTON + 4],
}
impl EventEmitter<WallpaperSettings> for WallpaperEditor {}
pub(crate) struct RowChoice(pub usize);
impl EventEmitter<RowChoice> for WallpaperEditor {}
impl EventEmitter<FontChoice> for WallpaperEditor {}
impl WallpaperEditor {
    pub(crate) fn new(window: &mut Window, forced_colors: bool, cx: &mut Context<Self>) -> Self {
        Self {
            font: cx.new(|cx| InputState::new(window, cx).placeholder("系统字体名称或本机字体文件绝对路径")),
            rows: cx.new(|cx| InputState::new(window, cx).placeholder("20")),
            code_font: cx.new(|cx| InputState::new(window, cx).placeholder(DEFAULT_CODE_FONT)),
            emoji_font: cx.new(|cx| InputState::new(window, cx).placeholder(gpui_wgpu::DEFAULT_EMOJI_FAMILY)),
            svg: cx.new(|cx| InputState::new(window, cx).placeholder("/完整/本机风景.svg")),
            dawn_seed: cx.new(|cx| InputState::new(window, cx).default_value(DEFAULT_DAWN_SEED.to_string())),
            choice: Choice::Dawn, active: false, status: None, topbar_inset: px(0.), embedded: false,
            palette: if forced_colors { NativePalette::Contrast } else { NativePalette::DivisionDark },
            started: Instant::now(), hover: std::array::from_fn(|_| ScalarTransition::new(0.)),
        }
    }
    fn font_field(&self, target: FontTarget) -> &Entity<InputState> {
        match target {
            FontTarget::Ui => &self.font,
            FontTarget::Code => &self.code_font,
            FontTarget::Emoji => &self.emoji_font,
        }
    }
    pub(crate) fn set_font(&self, choice: &FontChoice, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.font_field(choice.1);
        field.update(cx, |input, cx| input.set_value(choice.0.clone(), window, cx));
    }
    pub(crate) fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        if self.palette != palette { self.palette = palette; cx.notify(); }
    }

    pub(crate) fn set_active(&mut self, active: bool) {
        self.active = active;
        if !active { self.hover = std::array::from_fn(|_| ScalarTransition::new(0.)); }
    }
    /// Share the PreferencesPanel scroller while retaining the same inputs and drafts.
    pub(crate) fn set_embedded(&mut self, embedded: bool, cx: &mut Context<Self>) {
        if self.embedded != embedded {
            self.embedded = embedded;
            cx.notify();
        }
    }
    pub(crate) fn set_topbar_inset(&mut self, inset: Pixels, cx: &mut Context<Self>) {
        if self.topbar_inset == inset { return; }
        self.topbar_inset = inset;
        cx.notify();
    }
    fn button(&mut self, id: impl Into<ElementId>, label: impl Into<gpui::SharedString>,
        index: usize, window: &Window, cx: &mut Context<Self>,
    ) -> panel_style::Projected<Button> {
        let now = self.started.elapsed().as_secs_f64();
        if !self.active || !window.is_window_active() || !window.is_visible() {
            self.hover = std::array::from_fn(|_| ScalarTransition::new(0.));
        }
        let level = self.hover[index].sample(now);
        if self.hover[index].active(now) { window.request_animation_frame(); }
        let immediate = cx.reduce_motion() || self.palette == NativePalette::Contrast;
        panel_style::Projected(button(id, label, self.palette))
            .when(level > 0. && immediate, |b| b.underline())
            .when(level > 0. && !immediate, |b| b.relative().child(floating(12., level, false)))
            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                if !this.active || !window.is_window_active() || !window.is_visible() {
                    this.hover[index] = ScalarTransition::new(0.);
                    return;
                }
                let immediate = cx.reduce_motion() || matches!(this.palette, NativePalette::Contrast);
                let duration = if immediate { 0. } else if *hovered { 0.16 } else { 0.085 };
                this.hover[index].retarget(this.started.elapsed().as_secs_f64(), if *hovered { 1. } else { 0. }, duration);
                cx.notify();
            }))
    }
    pub(crate) fn set_settings(&mut self, settings: &WallpaperSettings, window: &mut Window, cx: &mut Context<Self>) {
        let (choice, path) = match &settings.source {
            WallpaperSource::DawnProcedural => (Choice::Dawn, ""),
            WallpaperSource::Svg(path) => (Choice::Svg, path.to_str().unwrap_or("")),
        };
        self.svg.update(cx, |input, cx| input.set_value(path.to_owned(), window, cx));
        self.dawn_seed.update(cx, |input, cx| input.set_value(settings.dawn_seed.to_string(), window, cx));
        self.choice = choice;
        self.status = None;
        cx.notify();
    }
    pub(crate) fn set_status(&mut self, status: Option<String>, cx: &mut Context<Self>) {
        self.status = status;
        cx.notify();
    }
    fn visible_input(&self) -> &Entity<InputState> {
        match self.choice { Choice::Dawn => &self.dawn_seed, Choice::Svg => &self.svg }
    }
    pub(crate) fn navigation_composing(&self, window: &mut Window, cx: &mut App) -> bool {
        let input = [&self.rows, &self.font, &self.code_font, &self.emoji_font].into_iter().find(|field| field.focus_handle(cx).is_focused(window)).unwrap_or(self.visible_input());
        self.active && input.focus_handle(cx).is_focused(window)
            && input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
    }
    fn is_composing(&self, window: &mut Window, cx: &mut App) -> bool {
        [&self.svg, &self.dawn_seed, &self.rows, &self.font, &self.code_font, &self.emoji_font].into_iter()
            .any(|input| input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()))
    }
    #[cfg(test)]
    pub(crate) fn test_visible_input(&self) -> Entity<InputState> { self.visible_input().clone() }
    fn settings(&self, cx: &App) -> Result<WallpaperSettings, String> {
        let settings = match self.choice {
            Choice::Dawn => WallpaperSettings {
                source: WallpaperSource::DawnProcedural,
                dawn_seed: parse_dawn_seed(self.dawn_seed.read(cx).value().as_ref())?,
            },
            Choice::Svg => WallpaperSettings {
                source: WallpaperSource::Svg(self.svg.read(cx).value().to_string().into()),
                // Root keeps the last applied seed independent of the Dawn draft.
                ..Default::default()
            },
        };
        settings.validate()?;
        Ok(settings)
    }
}
impl Render for WallpaperEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut choices = div().flex().flex_wrap().gap_2();
        for (index, (choice, label)) in CHOICES.into_iter().enumerate() {
            let selected = self.choice == choice;
            choices = choices.child(self.button(("wallpaper-source", index), if selected { format!("● {label}") } else { label.to_owned() }, index, window, cx).selected(selected)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if !this.active || !window.is_window_active() || this.choice == choice || this.is_composing(window, cx) { return; }
                    this.choice = choice;
                    cx.notify();
                })));
        }
        let field = |state: &Entity<InputState>| panel_style::input_with(state, self.palette,
            Some(|radius, lift| floating(radius, lift, false).into_any_element()));
        let input = field(self.visible_input());
        let rows = field(&self.rows);
        let fonts = [
            (FontTarget::Ui, "ui-font-label", "界面字体", "系统字体名称或本机文件路径，留空恢复默认", "font-apply", "应用字体"),
            (FontTarget::Code, "code-font-label", "代码字体", "用于代码块和差异预览，留空恢复 Maple Mono", "code-font-apply", "应用代码字体"),
            (FontTarget::Emoji, "emoji-font-label", "Emoji 字体", "系统字体名称或本机文件路径，留空恢复内置 Noto Color Emoji", "emoji-font-apply", "应用 Emoji 字体"),
        ].map(|(target, id, label, hint, apply, action)| (target, id, label, hint, apply, action, field(self.font_field(target))));
        let mut form = div().flex().flex_col().gap_3()
            .when(!self.embedded, |d| d.pr(px(24.))
                .child(div().mt(px(12.)).text_size(px(20.)).child("背景")))
            .child(choices)
            .when(self.choice == Choice::Dawn, |body| body
                .child("方块种子（0–4294967295）"))
            .when(self.choice == Choice::Svg, |body| body
                .child("本机 SVG 完整路径"))
            .child(input)
            .child(div().flex().gap_2()
                .child(self.button("wallpaper-apply", "应用", APPLY_BUTTON, window, cx)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if !this.active || !window.is_window_active() || this.is_composing(window, cx) { return; }
                        match this.settings(cx) {
                            Ok(settings) => { this.status = None; cx.emit(settings); }
                            Err(error) => this.status = Some(error),
                        }
                        cx.notify();
                    })))
                .child(self.button("wallpaper-reset", "恢复默认", RESET_BUTTON, window, cx)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if !this.active || !window.is_window_active() || this.is_composing(window, cx) { return; }
                        let settings = WallpaperSettings::default();
                        this.set_settings(&settings, window, cx);
                        cx.emit(settings);
                    }))));
        for (i, (target, id, label, hint, apply, action, input)) in fonts.into_iter().enumerate() {
            form = form.child(div().id(id).child(label).aria_description(hint))
                .child(input)
                .child(self.button(apply, action, FONT_BUTTON + i, window, cx)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !this.active || !window.is_window_active() || this.is_composing(window, cx) { return; }
                        cx.emit(target.choice(this.font_field(target).read(cx).value().as_ref()));
                    })));
        }
        let form = form
            .child(div().id("composer-rows-label").child("输入框最大可见行数").aria_description("自动增高的最大可见行数，默认 20"))
            .child(rows)
            .child(self.button("composer-rows-apply", "应用行数", FONT_BUTTON + 3, window, cx)
                .on_click(cx.listener(|this, _, window, cx| {
                    if !this.active || !window.is_window_active() || this.is_composing(window, cx) { return; }
                    let value = this.rows.read(cx).value();
                    match value.trim().parse::<usize>() {
                        Ok(rows) if rows > 0 => cx.emit(RowChoice(rows)),
                        _ => this.set_status(Some("可见行数请填写正整数".into()), cx),
                    }
                })))
            .when_some(self.status.clone(), |body, status| body.child(status));
        if self.embedded {
            return form.w_full().into_any_element();
        }
        // Keep the original title/form spacing within the scrollable body.
        let body = div().flex().flex_col().pt(px(24.))
            .child(div().min_h(px(48.)).text_size(px(24.))
                .text_color(rgb(if self.palette == NativePalette::Contrast { 0xffffff } else { 0xe8f4f5 }))
                .child("外观"))
            .child(form);
        div().id("wallpaper-editor").size_full().flex().flex_col().overflow_y_scroll()
            .child(panel_style::scroll_body(self.topbar_inset, body)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::parse_dawn_seed;

    #[test]
    #[ignore = "requires the local Fusion Pixel font"]
    fn default_pixel_font_uses_the_cosmic_family() {
        let bytes = std::fs::read(super::DEFAULT_FONT).unwrap();
        let (_, family) = gpui_wgpu::font_file_family(bytes);
        assert_eq!(family.as_deref(), Some("Fusion Pixel 10px Mono zh-Hans"));
    }

    #[test]
    fn dawn_seed_accepts_the_u32_range() {
        assert_eq!(parse_dawn_seed(" 619 ").unwrap(), 619);
        assert_eq!(parse_dawn_seed("0").unwrap(), 0);
        assert_eq!(parse_dawn_seed("4294967295").unwrap(), u32::MAX);
        for invalid in ["", "-1", "4294967296", "6.19", "组合中"] {
            assert!(parse_dawn_seed(invalid).is_err());
        }
    }
}
