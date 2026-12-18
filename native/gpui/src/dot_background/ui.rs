//! Appearance editor: drafts and explicit intents only; Root owns preparation and persistence.
use pion_native_dev::scroll::SmoothViewport;
use std::sync::Arc;
use gpui::{App, Context, Div, ElementId, Entity, EntityInputHandler, EventEmitter, Focusable, FontWeight,
    Pixels, Render, RenderImage, Window, div, prelude::*, px, rgb};
use gpui_base::{Button, input::{InputEvent, InputState}};
use pion_native_dev::p4_models::panel_style;
use crate::{composer_view::RunStyle, controls::appearance::Section, theme::NativePalette};
use super::{Landscape, WallpaperSettings, WallpaperSource, DEFAULT_DAWN_SEED};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice { Dawn, Landscape(Landscape), Svg }

const CHOICES: [(Choice, &str); 6] = [
    (Choice::Dawn, "黎明海面"),
    (Choice::Landscape(Landscape::Trail), "赛博废墟中的思考路径"),
    (Choice::Landscape(Landscape::Foundry), "橙光笼罩的巨型工业核心"),
    (Choice::Landscape(Landscape::Watch), "奥术环城与孤独守望者"),
    (Choice::Landscape(Landscape::Sanctum), "废墟圣环之心"),
    (Choice::Svg, "SVG 背景"),
];

pub(crate) fn landscape_names() -> impl Iterator<Item = &'static str> {
    CHOICES.into_iter().filter_map(|(choice, name)| matches!(choice, Choice::Landscape(_)).then_some(name))
}

const DEFAULT_FONT: &str = "Fusion Pixel 10px Mono zh-Hans";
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

    fn fallback(&self) -> gpui::SharedString {
        if self.1 == FontTarget::Code { "monospace" } else { ".SystemUIFont" }.into()
    }

    pub(crate) fn primary_family(&self, cx: &App) -> gpui::SharedString {
        Self::resolved_primary(self.resolve(cx).unwrap_or_else(|_| self.fallback()), cx)
    }

    fn named_family(&self, names: Vec<String>) -> Result<gpui::SharedString, String> {
        if let Some(name) = names.into_iter().find(|name| name.eq_ignore_ascii_case(&self.0)) {
            return Ok(name.into());
        }
        if self.1 != FontTarget::Emoji && self.0 == self.1.default_name() {
            return Ok(self.fallback());
        }
        Err("找不到此系统字体".into())
    }

    pub fn resolve(&self, cx: &App) -> Result<gpui::SharedString, String> {
        let system = cx.text_system();
        if !std::path::Path::new(&self.0).is_absolute() {
            return self.named_family(system.all_font_names());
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

pub(crate) struct WallpaperEditor {
    font: Entity<InputState>,
    code_font: Entity<InputState>,
    emoji_font: Entity<InputState>,
    pub(crate) rows: Entity<InputState>,
    pub(crate) run_style: RunStyle,
    svg: Entity<InputState>,
    dawn_seed: u32,
    choice: Choice,
    background: Section,
    fonts: Section,
    composer: Section,
    previews: [Option<Arc<RenderImage>>; CHOICES.len()],
    pub(crate) previews_started: bool,
    active: bool,
    status: Option<String>,
    topbar_inset: Pixels,
    embedded: bool,
    palette: NativePalette,
}
impl EventEmitter<WallpaperSettings> for WallpaperEditor {}
pub(crate) struct RowChoice(pub usize);
impl EventEmitter<RowChoice> for WallpaperEditor {}
impl EventEmitter<RunStyle> for WallpaperEditor {}
impl EventEmitter<FontChoice> for WallpaperEditor {}

impl Choice {
    fn index(self) -> usize {
        CHOICES.iter().position(|&(c, _)| c == self).unwrap()
    }

    fn settings(self, seed: u32, svg: &str) -> WallpaperSettings {
        let source = match self {
            Self::Dawn => WallpaperSource::DawnProcedural,
            Self::Landscape(scene) => WallpaperSource::Landscape(scene),
            Self::Svg => WallpaperSource::Svg(svg.trim().into()),
        };
        WallpaperSettings { source, dawn_seed: seed }
    }
}

impl WallpaperEditor {
    pub(crate) fn new(window: &mut Window, forced_colors: bool, cx: &mut Context<Self>) -> Self {
        let svg = cx.new(|cx| InputState::new(window, cx).placeholder("/完整/本机风景.svg，按回车切换"));
        cx.subscribe_in(&svg, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { shift: false, secondary: false }) {
                this.select(Choice::Svg, window, cx);
            }
        }).detach();
        Self {
            font: cx.new(|cx| InputState::new(window, cx).placeholder("系统字体名称或本机字体文件绝对路径")),
            rows: cx.new(|cx| InputState::new(window, cx).placeholder("20")),
            run_style: RunStyle::default(),
            code_font: cx.new(|cx| InputState::new(window, cx).placeholder(DEFAULT_CODE_FONT)),
            emoji_font: cx.new(|cx| InputState::new(window, cx).placeholder(gpui_wgpu::DEFAULT_EMOJI_FAMILY)),
            svg, dawn_seed: DEFAULT_DAWN_SEED, choice: Choice::Dawn,
            background: Section::new(true), fonts: Section::new(false), composer: Section::new(false),
            previews: Default::default(), previews_started: false,
            active: false, status: None, topbar_inset: px(0.), embedded: false,
            palette: if forced_colors { NativePalette::Contrast } else { NativePalette::DivisionDark },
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
    pub(crate) fn set_settings(&mut self, settings: &WallpaperSettings, window: &mut Window, cx: &mut Context<Self>) {
        if let WallpaperSource::Svg(path) = &settings.source {
            self.svg.update(cx, |input, cx| input.set_value(path.to_string_lossy().into_owned(), window, cx));
        }
        self.dawn_seed = settings.dawn_seed;
        self.adopt(&settings.source, cx);
    }

    pub(crate) fn adopt(&mut self, source: &WallpaperSource, cx: &mut Context<Self>) {
        self.choice = match source {
            WallpaperSource::DawnProcedural => Choice::Dawn,
            WallpaperSource::Landscape(scene) => Choice::Landscape(*scene),
            WallpaperSource::Svg(_) => Choice::Svg,
        };
        cx.notify();
    }

    pub(crate) fn set_status(&mut self, status: Option<String>, cx: &mut Context<Self>) {
        self.status = status;
        cx.notify();
    }

    pub(crate) fn show_gallery(&mut self, result: Result<Vec<u8>, String>, cx: &mut Context<Self>) {
        use pion_raytrace_lab::dot_matrix::WallpaperGallery;
        match result {
            Ok(bytes) => {
                let (w, h) = WallpaperGallery::SIZE;
                let sources = std::iter::once(Choice::Dawn).chain(Landscape::ALL.map(Choice::Landscape));
                for (choice, pixels) in sources.zip(bytes.chunks_exact(WallpaperGallery::FRAME_BYTES)) {
                    let image = image::RgbaImage::from_raw(w, h, pixels.to_vec()).unwrap();
                    self.previews[choice.index()] = Some(Arc::new(RenderImage::new([image::Frame::new(image)])));
                }
            }
            Err(error) => self.status = Some(format!("背景预览失败：{error}")),
        }
        cx.notify();
    }

    pub(crate) fn set_svg_preview(&mut self, image: Arc<RenderImage>, window: &mut Window) {
        if let Some(old) = self.previews[Choice::Svg.index()].replace(image) {
            let _ = window.drop_image(old);
        }
    }

    fn visible_inputs(&self) -> impl Iterator<Item = &Entity<InputState>> {
        self.background.open().then_some(&self.svg).into_iter()
            .chain(self.fonts.open().then_some([&self.font, &self.code_font, &self.emoji_font]).into_iter().flatten())
            .chain(self.composer.open().then_some(&self.rows))
    }

    pub(crate) fn navigation_composing(&self, window: &mut Window, cx: &mut App) -> bool {
        self.active && self.visible_inputs().any(|input| input.focus_handle(cx).is_focused(window)
            && input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()))
    }

    fn editing(&self, window: &mut Window, cx: &mut App) -> bool {
        let active = window.is_window_active();
        #[cfg(test)]
        let active = active || cx.try_global::<tests::GalleryLayout>().is_some();
        self.active && active && !self.visible_inputs()
            .any(|input| input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()))
    }

    #[cfg(test)]
    pub(crate) fn test_visible_input(&self) -> Entity<InputState> { self.visible_inputs().next().unwrap().clone() }

    fn select(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        if !self.background.open() || !self.editing(window, cx) { return; }
        let path = self.svg.read(cx).value();
        if choice == Choice::Svg && path.trim().is_empty() {
            self.svg.focus_handle(cx).focus(window, cx);
            return;
        }
        let settings = choice.settings(self.dawn_seed, path.as_ref());
        match settings.validate() {
            Ok(()) => cx.emit(settings),
            Err(error) => self.set_status(Some(error), cx),
        }
    }

    fn gallery(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let enabled = self.active && self.background.open();
        let mut grid = div().w_full().min_w_0().flex().flex_wrap().gap_3();
        for (i, (choice, label)) in CHOICES.into_iter().enumerate() {
            let id = ElementId::from(("wallpaper-source", i));
            let selected = self.choice == choice;
            let ink = if selected { p.selection_ink() } else { p.colors().text };
            let mut preview = div().relative().w_full().aspect_ratio(16. / 9.).rounded(px(10.))
                .flex().items_center().justify_center();
            if let Some(image) = self.previews[i].clone() {
                preview = preview.bg(rgb(0)).child(gpui::img(image).absolute().inset_0().size_full()
                    .object_fit(gpui::ObjectFit::Contain).rounded(px(10.)));
            } else if choice == Choice::Svg {
                preview = preview.text_color(rgb(p.colors().muted)).text_size(px(18.)).child("＋  本机 SVG");
            }
            let button = panel_style::selection_card(Button::new(id.clone()).disabled(!enabled)
                .when(enabled, |b| b.cursor_pointer()).accessibility_label(label)
                .focus_visible(|s| s.underline()), selected, p)
                .w(px(270.)).h_auto().flex_grow(1.).gap_2()
                .child(preview)
                .child(div().w_full().flex().items_center().gap_2().text_size(px(18.)).text_color(rgb(ink))
                    .when(selected, |d| d.font_weight(FontWeight::SEMIBOLD).child("✓"))
                    .child(div().flex_1().min_w_0().whitespace_normal().text_left().child(label)));
            grid = grid.child(panel_style::selection_feedback(button, id, 0, enabled, 15., p, window, cx)
                .on_click(cx.listener(move |view, _, window, cx| view.select(choice, window, cx))).with_images());
        }
        #[cfg(test)]
        let grid = grid.on_children_prepainted(|cards, _, cx| {
            if let Some(layout) = cx.try_global::<tests::GalleryLayout>() { layout.0.replace(cards.to_vec()); }
        });
        div().w_full().flex().flex_col().gap_3().child(grid)
            .child(panel_style::settings_row("本机 SVG 路径", "", p))
            .child(panel_style::input(&self.svg, p, cx))
    }

    fn font_controls(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let mut body = panel_style::settings_surface(p, cx);
        for (target, id, name, hint) in [
            (FontTarget::Ui, "font-apply", "界面字体", "系统字体名称或本机文件路径，留空恢复默认"),
            (FontTarget::Code, "code-font-apply", "代码字体", "用于代码块、差异预览和终端，留空恢复 Maple Mono"),
            (FontTarget::Emoji, "emoji-font-apply", "Emoji 字体", "留空恢复内置 Noto Color Emoji"),
        ] {
            let action = panel_style::action(id, "应用", self.active && self.fonts.open(), 0, p, window, cx)
                .accessibility_label(format!("应用{name}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.fonts.open() && this.editing(window, cx) {
                        cx.emit(target.choice(this.font_field(target).read(cx).value().as_ref()));
                    }
                }));
            body = body.child(panel_style::settings_row(name, "", p).child(action))
                .child(div().id(target.key()).aria_description(hint).child(panel_style::input(self.font_field(target), p, cx)));
        }
        body
    }

    fn row_controls(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let enabled = self.active && self.composer.open();
        let mut styles = panel_style::actions();
        for (id, label, style) in [("run-text", "动态文字", RunStyle::Text), ("run-pixels", "像素动画", RunStyle::Pixels)] {
            let selected = self.run_style == style;
            styles = styles.child(panel_style::action(id, label, enabled, 0, p, window, cx)
                .selected(selected)
                .aria_toggled(if selected { gpui::Toggled::True } else { gpui::Toggled::False })
                .when(selected, |b| b.text_color(rgb(p.selection_ink())).underline())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.run_style != style && this.composer.open() && this.editing(window, cx) { cx.emit(style); }
                })));
        }
        let action = panel_style::action("composer-rows-apply", "应用行数", enabled, 0, p, window, cx)
            .on_click(cx.listener(|this, _, window, cx| {
                if !this.composer.open() || !this.editing(window, cx) { return; }
                let value = this.rows.read(cx).value();
                match value.trim().parse::<usize>() {
                    Ok(rows) if rows > 0 => cx.emit(RowChoice(rows)),
                    _ => this.set_status(Some("可见行数请填写正整数".into()), cx),
                }
            }));
        panel_style::settings_surface(p, cx)
            .child(panel_style::settings_row("状态栏运行提示", "", p).child(styles))
            .child(panel_style::settings_row("最大可见行数", "", p).child(action))
            .child(panel_style::input(&self.rows, p, cx))
    }
}

impl Render for WallpaperEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let gallery = self.background.visible().then(|| self.gallery(window, cx));
        let fonts = self.fonts.visible().then(|| self.font_controls(window, cx));
        let rows = self.composer.visible().then(|| self.row_controls(window, cx));
        let form = div().w_full().min_w_0().flex().flex_col().gap_4()
            .child(self.background.render("appearance-background", "背景", CHOICES[self.choice.index()].1.into(),
                self.active, p, gallery, |view, window, cx| {
                    if view.editing(window, cx) { view.background.toggle(cx); cx.notify(); }
                }, window, cx))
            .child(self.fonts.render("appearance-fonts", "页面字体", "界面 · 代码 · Emoji".into(),
                self.active, p, fonts, |view, window, cx| {
                    if view.editing(window, cx) { view.fonts.toggle(cx); cx.notify(); }
                }, window, cx))
            .child(self.composer.render("appearance-composer", "输入框", "运行提示 · 自动增高".into(),
                self.active, p, rows, |view, window, cx| {
                    if view.editing(window, cx) { view.composer.toggle(cx); cx.notify(); }
                }, window, cx))
            .when_some(self.status.as_deref(), |d, status| d.child(panel_style::settings_hint(status, p)));
        if self.embedded { return form.into_any_element(); }
        div().id("wallpaper-editor").size_full().flex().flex_col().smooth_y(window, cx, None)
            .child(panel_style::scroll_body(self.topbar_inset, panel_style::settings_page(p).child(form))).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_families_use_installed_names_or_platform_fallbacks() {
        use super::FontTarget;
        let ui = FontTarget::Ui.choice("  ");
        let pixel = "Fusion Pixel 10px Mono zh-Hans";
        assert_eq!(ui.0, pixel);
        assert_eq!(ui.named_family(vec![pixel.into()]).unwrap().as_str(), pixel);
        assert_eq!(ui.named_family(vec![]).unwrap().as_str(), ".SystemUIFont");
        assert_eq!(FontTarget::Code.choice("").named_family(vec![]).unwrap().as_str(), "monospace");
        assert!(FontTarget::Ui.choice("Missing").named_family(vec![]).is_err());
    }

    #[test]
    fn local_font_family_matches_the_bundled_face() {
        let (_, family) = gpui_wgpu::font_file_family(pion_native_dev::emoji::FONT.to_vec());
        assert_eq!(family.as_deref(), Some(gpui_wgpu::DEFAULT_EMOJI_FAMILY));
    }

    #[derive(Default)]
    pub(super) struct GalleryLayout(pub(super) std::cell::RefCell<Vec<gpui::Bounds<Pixels>>>);
    impl gpui::Global for GalleryLayout {}

    #[test]
    fn gallery_wraps_and_clicking_an_image_emits_the_choice_immediately() {
        use gpui::{AnyWindowHandle, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput,
            WindowBounds, WindowOptions, bounds, point, size};
        use std::{cell::RefCell, rc::Rc};
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            cx.set_global(GalleryLayout::default());
            for width in [1000., 390.] {
                let selected = Rc::new(RefCell::new(Vec::new()));
                let mut editor = None;
                let win = cx.open_window(WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(width), px(900.))))),
                    ..Default::default()
                }, |window, cx| {
                    let view = cx.new(|cx| WallpaperEditor::new(window, false, cx));
                    view.update(cx, |view, cx| {
                        view.set_active(true);
                        view.set_settings(&WallpaperSettings { dawn_seed: 42, ..Default::default() }, window, cx);
                        let pixels = image::RgbaImage::new(16, 9);
                        view.previews[1] = Some(Arc::new(RenderImage::new([image::Frame::new(pixels)])));
                    });
                    let output = selected.clone();
                    cx.subscribe(&view, move |_, event: &WallpaperSettings, _| output.borrow_mut().push(event.clone())).detach();
                    editor = Some(view.clone());
                    cx.new(|cx| gpui_base::Root::new(view, window, cx))
                }).unwrap();
                AnyWindowHandle::from(win).update(cx, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                    let cards = cx.global::<GalleryLayout>().0.take();
                    assert_eq!(cards.len(), CHOICES.len());
                    assert_eq!(cards[0].top() == cards[1].top(), width > 700., "{cards:?}");
                    assert!(cards.iter().all(|r| r.size.height > px(140.) && r.right() <= px(width)), "{cards:?}");
                    let position = cards[1].center();
                    window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left, position, click_count: 1, ..Default::default()
                    }), cx);
                    window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left, position, click_count: 1, ..Default::default()
                    }), cx);
                    editor.as_ref().unwrap().update(cx, |view, cx| {
                        view.fonts.reveal();
                        view.font.update(cx, |field, cx| field.set_value("In progress", window, cx));
                        view.fonts.toggle(cx);
                        assert!(!view.visible_inputs().any(|input| *input == view.font));
                        view.fonts.reveal();
                        assert_eq!(view.font.read(cx).value().as_ref(), "In progress");
                    });
                }).unwrap();
                assert_eq!(*selected.borrow(), [WallpaperSettings { source: WallpaperSource::Landscape(Landscape::Trail), dawn_seed: 42 }], "width {width}");
            }
            cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
    }

    #[test]
    fn each_thumbnail_selects_its_source_with_the_existing_dawn_seed() {
        for (index, (choice, label)) in CHOICES.into_iter().enumerate() {
            assert_eq!(choice.index(), index);
            let settings = choice.settings(42, "/local/test.svg");
            assert_eq!(settings.dawn_seed, 42);
            assert!(settings.validate().is_ok());
            match settings.source {
                WallpaperSource::DawnProcedural => assert_eq!(label, "黎明海面"),
                WallpaperSource::Landscape(scene) => assert_eq!(scene, Landscape::ALL[index - 1]),
                WallpaperSource::Svg(path) => assert_eq!(path.to_str(), Some("/local/test.svg")),
            }
        }
    }
}
