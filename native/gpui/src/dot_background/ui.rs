//! Appearance editor: drafts and explicit intents only; Root owns preparation and persistence.
use std::time::Instant;
use gpui::{prelude::*, div, px, rgb, App, Context, ElementId, Entity, EventEmitter, Render, Window};
use gpui_base::Button;
use pion_ui::animation::ScalarTransition;
use gpui_base::input::{Input, InputState};
use crate::{theme::NativePalette, workbench_controls::button};
use super::{DotSettings, ANIMATIONS};

pub(crate) struct DotEditor {
    text: Entity<InputState>,
    svg: Entity<InputState>,
    brightness: Entity<InputState>,
    bloom: Entity<InputState>,
    gradient_direction: Entity<InputState>,
    gradient_animated: bool,
    animation: String,
    active: bool,
    status: Option<String>,
    palette: NativePalette,
    started: Instant,
    hover: [ScalarTransition; 10],
}
impl EventEmitter<DotSettings> for DotEditor {}
impl DotEditor {
    pub(crate) fn new(window: &mut Window, forced_colors: bool, cx: &mut Context<Self>) -> Self {
        let defaults = DotSettings::default();
        Self {
            text: cx.new(|cx| InputState::new(window, cx).default_value(defaults.text).placeholder("点阵文字")),
            svg: cx.new(|cx| InputState::new(window, cx).placeholder("可选：/完整/本机图形.svg（留空使用文字）")),
            brightness: cx.new(|cx| InputState::new(window, cx).default_value(defaults.brightness.to_string()).placeholder("0–400")),
            bloom: cx.new(|cx| InputState::new(window, cx).default_value(defaults.bloom.to_string()).placeholder("0–300")),
            gradient_direction: cx.new(|cx| InputState::new(window, cx).default_value(defaults.gradient_direction.to_string()).placeholder("0–359")),
            gradient_animated: defaults.gradient_animated,
            animation: defaults.animation, active: false, status: None,
            palette: if forced_colors { NativePalette::Contrast } else { NativePalette::Tidal },
            started: Instant::now(), hover: std::array::from_fn(|_| ScalarTransition::new(0.)),
        }
    }
    pub(crate) fn set_active(&mut self, active: bool) {
        self.active = active;
        if !active { self.hover = std::array::from_fn(|_| ScalarTransition::new(0.)); }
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
        let colors = self.palette.colors();
        button(id, label, self.palette).bg(rgb(colors.accent).opacity(level * 0.16))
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
    pub(crate) fn set_settings(&mut self, settings: &DotSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |input, cx| input.set_value(settings.text.clone(), window, cx));
        self.svg.update(cx, |input, cx| input.set_value(settings.svg_path.as_ref().and_then(|p| p.to_str()).unwrap_or("").to_owned(), window, cx));
        self.brightness.update(cx, |input, cx| input.set_value(settings.brightness.to_string(), window, cx));
        self.bloom.update(cx, |input, cx| input.set_value(settings.bloom.to_string(), window, cx));
        self.gradient_direction.update(cx, |input, cx| input.set_value(settings.gradient_direction.to_string(), window, cx));
        self.gradient_animated = settings.gradient_animated;
        self.animation = settings.animation.clone();
        self.status = None;
        cx.notify();
    }
    pub(crate) fn set_status(&mut self, status: Option<String>, cx: &mut Context<Self>) {
        self.status = status;
        cx.notify();
    }
    fn settings(&self, cx: &App) -> Result<DotSettings, String> {
        let path = self.svg.read(cx).value().to_string();
        let number = |input: &Entity<InputState>, label: &str| -> Result<u16, String> {
            input.read(cx).value().trim().parse::<u16>().map_err(|_| format!("{label}请填写非负整数"))
        };
        let settings = DotSettings {
            text: self.text.read(cx).value().to_string(),
            svg_path: (!path.is_empty()).then(|| path.into()), animation: self.animation.clone(),
            brightness: number(&self.brightness, "亮度")?,
            bloom: number(&self.bloom, "Bloom")?,
            gradient_direction: number(&self.gradient_direction, "渐变方向")?,
            gradient_animated: self.gradient_animated,
        };
        settings.validate()?;
        Ok(settings)
    }
}
impl Render for DotEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut choices = div().flex().flex_wrap().gap_2();
        for (index, (key, label)) in ANIMATIONS.into_iter().enumerate() {
            let selected = self.animation == key;
            choices = choices.child(self.button(("dot-animation", index), if selected { format!("● {label}") } else { label.to_owned() }, index, window, cx).selected(selected)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if !this.active || !window.is_window_active() { return; }
                    this.animation = key.to_owned();
                    cx.notify();
                })));
        }
        let mut gradient_choices = div().flex().flex_wrap().gap_2();
        for (index, enabled, label) in [(8, true, "启用渐变动画"), (9, false, "停用渐变动画")] {
            let selected = self.gradient_animated == enabled;
            gradient_choices = gradient_choices.child(self.button(("dot-gradient", index), label, index, window, cx).selected(selected)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if !this.active || !window.is_window_active() { return; }
                    this.gradient_animated = enabled;
                    cx.notify();
                })));
        }
        div().id("dot-background-editor").w_full().h_full().overflow_y_scroll().flex().flex_col().gap_3().pr(px(24.))
            .child("主题（暂未开放）")
            .child(div().mt(px(12.)).text_size(px(20.)).child("动态点阵"))
            .child("自定义文字")
            .child(Input::new(&self.text))
            .child("本机 SVG（可选，优先使用）")
            .child(Input::new(&self.svg))
            .child("文件仅在应用时读取；支持独立 SVG 矢量与系统字体文字。")
            .child("点阵亮度（%，0–400）")
            .child(Input::new(&self.brightness))
            .child("点阵 Bloom（%，0–300）")
            .child(Input::new(&self.bloom))
            .child("渐变移动方向（°，0–359）")
            .child(Input::new(&self.gradient_direction))
            .child("0° 向右 · 90° 向下 · 180° 向左 · 270° 向上；45° 右下，315° 右上。")
            .child(gradient_choices)
            .child("动画只改变固定点阵的亮暗与颜色；点的位置和大小保持固定。静态冻结全部动画。")
            .child(choices)
            .child(div().flex().gap_2()
                .child(self.button("dot-background-apply", "应用", 6, window, cx)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if !this.active || !window.is_window_active() { return; }
                        match this.settings(cx) {
                            Ok(settings) => { this.status = None; cx.emit(settings); }
                            Err(error) => this.status = Some(error),
                        }
                        cx.notify();
                    })))
                .child(self.button("dot-background-reset", "恢复默认", 7, window, cx)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if !this.active || !window.is_window_active() { return; }
                        let settings = DotSettings::default();
                        this.set_settings(&settings, window, cx);
                        cx.emit(settings);
                    }))))
            .when_some(self.status.clone(), |body, status| body.child(status))
    }
}
