//! Appearance editor: drafts and explicit intents only; Root owns preparation and persistence.
use std::time::Instant;
use gpui::{prelude::*, div, px, rgb, App, Context, ElementId, Entity, EntityInputHandler, EventEmitter, Focusable, Pixels, Render, Window};
use gpui_base::{Button, input::InputState};
use pion_native_dev::p4_models::panel_style;
use pion_ui::animation::ScalarTransition;
use crate::{controls::content_glass::{SurfaceLevel, surface}, theme::NativePalette, workbench_controls::button};
use super::{WallpaperSettings, WallpaperSource, DEFAULT_DAWN_SEED};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice { Dawn, Svg }

const CHOICES: [(Choice, &str); 2] = [(Choice::Dawn, "黎明海面（程序生成）"), (Choice::Svg, "SVG 背景")];
const APPLY_BUTTON: usize = CHOICES.len();
const RESET_BUTTON: usize = APPLY_BUTTON + 1;

fn parse_dawn_seed(raw: &str) -> Result<u32, String> {
    raw.trim().parse().map_err(|_| "方块种子请填写 0–4294967295 范围内的整数".into())
}

pub(crate) struct WallpaperEditor {
    svg: Entity<InputState>,
    dawn_seed: Entity<InputState>,
    choice: Choice,
    active: bool,
    status: Option<String>,
    topbar_inset: Pixels,
    embedded: bool,
    palette: NativePalette,
    started: Instant,
    hover: [ScalarTransition; RESET_BUTTON + 1],
}
impl EventEmitter<WallpaperSettings> for WallpaperEditor {}
impl WallpaperEditor {
    pub(crate) fn new(window: &mut Window, forced_colors: bool, cx: &mut Context<Self>) -> Self {
        Self {
            svg: cx.new(|cx| InputState::new(window, cx).placeholder("/完整/本机风景.svg")),
            dawn_seed: cx.new(|cx| InputState::new(window, cx).default_value(DEFAULT_DAWN_SEED.to_string())),
            choice: Choice::Dawn, active: false, status: None, topbar_inset: px(0.), embedded: false,
            palette: if forced_colors { NativePalette::Contrast } else { NativePalette::Tidal },
            started: Instant::now(), hover: std::array::from_fn(|_| ScalarTransition::new(0.)),
        }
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
    ) -> Button {
        let now = self.started.elapsed().as_secs_f64();
        if !self.active || !window.is_window_active() || !window.is_visible() {
            self.hover = std::array::from_fn(|_| ScalarTransition::new(0.));
        }
        let level = self.hover[index].sample(now);
        if self.hover[index].active(now) { window.request_animation_frame(); }
        let tint = if self.palette == NativePalette::Contrast { rgb(0xffffff).opacity(level * 0.16).into() }
            else { panel_style::hover_tint(level * 0.20) };
        button(id, label, self.palette).bg(tint)
            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                if !this.active || !window.is_window_active() || !window.is_visible() {
                    this.hover[index] = ScalarTransition::new(0.);
                    return;
                }
                let immediate = cx.reduce_motion() || matches!(this.palette, NativePalette::Contrast);
                let duration = if immediate { 0. } else if *hovered { 0.16 } else { 0.22 };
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
        let input = self.visible_input();
        self.active && input.focus_handle(cx).is_focused(window)
            && input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
    }
    fn is_composing(&self, window: &mut Window, cx: &mut App) -> bool {
        [&self.svg, &self.dawn_seed].into_iter()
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
            Some(|radius| surface(SurfaceLevel::Raised, radius).into_any_element()));
        let input = field(self.visible_input());
        let form = div().flex().flex_col().gap_3()
            .when(!self.embedded, |d| d.pr(px(24.))
                .child(div().mt(px(12.)).text_size(px(20.)).child("背景")))
            .child(choices)
            .when(self.choice == Choice::Dawn, |body| body
                .child("着色器绘制全窗风景，应用新种子可改变方块排列。")
                .child("方块种子（0–4294967295）"))
            .when(self.choice == Choice::Svg, |body| body
                .child("保留本机 SVG 的原色、完整构图和支持的动画。玻璃与直视画面共用同一帧。")
                .child("本机 SVG 完整路径"))
            .child(input)
            .when(self.choice == Choice::Svg, |body| body
                .child("支持内联 animate 和 animateTransform 的基本用法，脚本和外部资源关闭。"))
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
                    }))))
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
    fn dawn_seed_accepts_the_u32_range() {
        assert_eq!(parse_dawn_seed(" 619 ").unwrap(), 619);
        assert_eq!(parse_dawn_seed("0").unwrap(), 0);
        assert_eq!(parse_dawn_seed("4294967295").unwrap(), u32::MAX);
        for invalid in ["", "-1", "4294967296", "6.19", "组合中"] {
            assert!(parse_dawn_seed(invalid).is_err());
        }
    }
}
