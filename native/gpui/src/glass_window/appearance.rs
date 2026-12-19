//! Restore the window's appearance and connect edits to its UI store.
use super::{Destination, Graphics, MainView, RootView, SvgFrames, graphics_settings::GraphicsSettings, opening};
use crate::dot_background::{PreparedBackground, WallpaperSettings, prepare_background, ui::{FontChoice, FontTarget, RowChoice}};
use crate::p4_models::panel_style::CodeFont;
use gpui::{App, Context, Entity, FontFallbacks, SharedString, Window};

pub(super) fn restore(
    content: &Entity<MainView>, graphics: &Graphics, wallpaper_error: Option<String>,
    window: &mut Window, cx: &mut App,
) -> (SharedString, FontFallbacks) {
    let font_editor = content.read(cx).wallpaper_editor.clone();
    let rows = graphics.borrow().ui_store.composer_rows();
    let run_style = graphics.borrow().ui_store.run_style();
    content.update(cx, |view, cx| {
        view.set_row_limit(rows, cx);
        view.set_run_style(run_style, cx);
    });
    font_editor.read(cx).rows.clone().update(cx, |input, cx| input.set_value(rows.to_string(), window, cx));
    let [choice, code, emoji] = [FontTarget::Ui, FontTarget::Code, FontTarget::Emoji]
        .map(|target| graphics.borrow().ui_store.font(target));
    font_editor.update(cx, |editor, cx| {
        for font in [&choice, &code, &emoji] { editor.set_font(font, window, cx); }
    });
    cx.set_global(CodeFont(code.primary_family(cx)));
    let ui_font = choice.primary_family(cx);
    let emoji_fonts = gpui_wgpu::emoji_fallbacks(&emoji.resolve(cx)
        .unwrap_or_else(|_| gpui_wgpu::DEFAULT_EMOJI_FAMILY.into()));

    let (settings, show_background) = {
        let state = graphics.borrow();
        (state.wallpaper_settings.clone(), state.oneiron && !state.preferences.forced_colors)
    };
    let preparation_error = if show_background {
        let (mut source, error) = match prepare_background(&settings, || cx.svg_renderer()) {
            Ok(source) => (source, None),
            Err(error) => (PreparedBackground::empty_svg(), Some(error)),
        };
        if let Some(image) = source.svg_preview() {
            font_editor.update(cx, |editor, _| editor.set_svg_preview(image, window));
        }
        let mut state = graphics.borrow_mut();
        state.static_wallpaper = !settings.uses_shader_clock();
        state.svg = source.take_playback().map(SvgFrames::new);
        state.pending_wallpaper = Some(source);
        error
    } else { None };
    content.update(cx, |view, cx| {
        view.set_wallpaper(&settings, window, cx);
        view.set_wallpaper_status(preparation_error.or(wallpaper_error), cx);
    });
    (ui_font, emoji_fonts)
}

pub(super) fn subscribe(
    content: &Entity<MainView>, graphics_settings: &Entity<GraphicsSettings>, opening_editor: &Entity<opening::Editor>,
    window: &mut Window, cx: &mut Context<RootView>,
) {
    cx.subscribe_in(graphics_settings, window, RootView::graphics_action).detach();
    cx.subscribe_in(opening_editor, window, |this, editor, config: &opening::Config, window, cx| {
        if this.settings_destination() != Some(Destination::Appearance) || !this.workbench_overlay_clear(window, cx) { return; }
        let mut g = this.graphics.borrow_mut();
        let result = g.ui_store.save_opening(*config);
        editor.update(cx, |editor, cx| editor.saved(result, !g.ui_store.disabled(), cx));
    }).detach();
    let font_editor = content.read(cx).wallpaper_editor.clone();
    cx.subscribe_in(&font_editor, window, |this, _, style: &crate::composer_view::RunStyle, _, cx| {
        if !this.settings_open || this.graphics.borrow().closing { return; }
        let result = this.graphics.borrow_mut().ui_store.save_run_style(*style);
        this.content.update(cx, |view, cx| match result {
            Ok(()) => view.set_run_style(*style, cx),
            Err(error) => view.set_wallpaper_status(Some(error), cx),
        });
    }).detach();
    cx.subscribe_in(&font_editor, window, |this, editor, rows: &RowChoice, _, cx| {
        if !this.settings_open || this.graphics.borrow().closing { return; }
        let result = this.graphics.borrow_mut().ui_store.save_composer_rows(rows.0);
        if result.is_ok() { this.content.update(cx, |view, cx| view.set_row_limit(rows.0, cx)); }
        editor.update(cx, |editor, cx| editor.set_status(result.err(), cx));
    }).detach();
    cx.subscribe_in(&font_editor, window, |this, editor, choice: &FontChoice, window, cx| {
        if !this.settings_open || this.graphics.borrow().closing { return; }
        let result = choice.resolve(cx).and_then(|family| {
            this.graphics.borrow_mut().ui_store.save_font(choice)?;
            match choice.1 {
                FontTarget::Ui => this.ui_font = FontChoice::resolved_primary(family, cx),
                FontTarget::Code => {
                    let primary = FontChoice::resolved_primary(family, cx);
                    cx.set_global(CodeFont(primary));
                }
                FontTarget::Emoji => this.emoji_fonts = gpui_wgpu::emoji_fallbacks(&family),
            }
            window.refresh();
            Ok(())
        });
        editor.update(cx, |editor, cx| {
            if result.is_ok() { editor.set_font(choice, window, cx); }
            editor.set_status(result.err(), cx);
        });
    }).detach();
    cx.subscribe_in(content, window, |this, owner, settings: &WallpaperSettings, window, cx| {
        if owner != &this.content || !this.settings_open || !window.is_window_active()
            || this.graphics.borrow().closing
            || crate::sidebar::section_title(this.graphics.borrow().sidebar.borrow().section) != "外观" { return; }
        let reuse = {
            let state = this.graphics.borrow();
            !state.preferences.forced_colors && state.oneiron && settings.uses_shader_clock()
                && state.wallpaper_settings == *settings
        };
        let mut preview = None;
        let result = if reuse {
            this.graphics.borrow_mut().apply_wallpaper(settings, None)
        } else {
            prepare_background(settings, || cx.svg_renderer()).and_then(|source| {
                preview = source.svg_preview();
                this.graphics.borrow_mut().apply_wallpaper(settings, Some(source))
            })
        };
        let state = this.graphics.borrow();
        let status = match result {
            Ok(()) if state.preferences.forced_colors => Some("背景已保存，高对比模式下隐藏".to_owned()),
            Ok(()) => None,
            Err(error) => Some(error),
        };
        let editor = owner.read(cx).wallpaper_editor.clone();
        editor.update(cx, |editor, cx| {
            if let Some(image) = preview { editor.set_svg_preview(image, window); }
            editor.adopt(&state.wallpaper_settings.source, cx);
            editor.set_status(status, cx);
        });
        cx.notify();
        window.refresh();
    }).detach();
}
