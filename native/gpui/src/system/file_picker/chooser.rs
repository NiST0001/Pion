use super::{Picker, PickerOutcome, panel};
use crate::theme::NativePalette;
use gpui::{AnyElement, App, Bounds, Context, MouseButton, Render, ResizeEdge, Window, WindowBounds,
    WindowBackgroundAppearance, WindowOptions, div, prelude::*, px, rgb, rgba, size};

fn background(palette: NativePalette) -> (WindowBackgroundAppearance, gpui::Rgba) {
    let panel = palette.colors().panel;
    match palette {
        NativePalette::Contrast => (WindowBackgroundAppearance::Opaque, rgb(panel)),
        NativePalette::DivisionDark => (WindowBackgroundAppearance::Blurred, rgba(panel << 8 | 0xb8)),
    }
}

struct Chooser {
    picker: Picker,
    project: Option<String>,
    palette: NativePalette,
}

pub(crate) fn present(picker: Picker, project: Option<&str>, palette: NativePalette,
    window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let (id, _) = picker.borrow().pending()?;
    let parent = window.window_handle();
    window.use_keyed_state(("chooser-request", id), cx, |window, cx| {
        let display = window.display(cx);
        let display_id = display.as_ref().map(|d| d.id());
        let mut extent = size(px(1440.), px(960.));
        if let Some(display) = display {
            let available = display.visible_bounds().size;
            extent.width = extent.width.min(available.width * 0.92);
            extent.height = extent.height.min(available.height * 0.90);
        }
        let options = WindowOptions {
            window_background: background(palette).0,
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(display_id, extent, cx))),
            display_id, window_min_size: Some(size(px(540.), px(380.))), is_resizable: true,
            app_id: Some("dev.pion.native".into()), ..Default::default()
        };
        let picker = picker.clone();
        let project = project.map(str::to_owned);
        cx.defer(move |cx| {
            if picker.borrow().pending().map(|p| p.0) != Some(id) || picker.borrow().child.is_some() { return; }
            let state = picker.clone();
            let opened = cx.open_window(options, move |window, cx| {
                window.set_window_title("Oneiron — 文件管理器");
                state.borrow_mut().child = Some(window.window_handle());
                let closing = state.clone();
                window.on_window_should_close(cx, move |_, _| {
                    closing.borrow_mut().resolve(id, PickerOutcome::Cancelled);
                    true
                });
                let view = cx.new(|cx| {
                    cx.on_release(move |_: &mut Chooser, cx| {
                        let _ = parent.update(cx, |_, window, _| { window.activate_window(); window.refresh(); });
                    }).detach();
                    Chooser { picker: state, project, palette }
                });
                cx.new(|cx| gpui_base::Root::new(view, window, cx))
            });
            if let Err(error) = opened {
                picker.borrow_mut().resolve(id, PickerOutcome::Unknown(format!("打开文件管理器失败：{error}")));
                let _ = parent.update(cx, |_, window, _| window.refresh());
            }
        });
    });
    // Keep the original request modal in the workspace. A click raises its own window.
    Some(div().id("chooser-owner").absolute().inset_0().occlude()
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            if let Some(child) = picker.borrow().child {
                let _ = child.update(cx, |_, w, _| w.activate_window());
            }
            cx.stop_propagation();
        }).on_scroll(|_, w, cx| { w.prevent_default(); cx.stop_propagation(); }).into_any_element())
}

impl Render for Chooser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.palette.colors();
        let popup = gpui_base::DialogPopup::new().relative().flex().flex_col().overflow_hidden()
            .w(window.viewport_size().width).bg(background(self.palette).1).text_color(rgb(colors.text)).text_size(px(17.));
        let body = panel::overlay(self.picker.clone(), self.project.as_deref(), popup, self.palette, window, cx);
        div().relative().size_full().children(body)
    }
}

#[test]
fn chooser_blurs_only_the_translucent_palette() {
    let (mode, tint) = background(NativePalette::DivisionDark);
    assert_eq!(mode, WindowBackgroundAppearance::Blurred);
    assert!(tint.a > 0. && tint.a < 1.);
    let (mode, tint) = background(NativePalette::Contrast);
    assert_eq!(mode, WindowBackgroundAppearance::Opaque);
    assert_eq!(tint.a, 1.);
}

pub(super) fn handles() -> impl Iterator<Item = gpui::Div> {
    use gpui::CursorStyle::{ResizeLeftRight, ResizeUpDown};
    use ResizeEdge::*;
    [Left, Right, Top, Bottom].into_iter().map(|edge| {
        let strip = div().absolute().occlude();
        let strip = match edge {
            Left => strip.left_0().top_0().h_full().w(px(7.)).cursor(ResizeLeftRight),
            Right => strip.right_0().top_0().h_full().w(px(7.)).cursor(ResizeLeftRight),
            Top => strip.left_0().top_0().w_full().h(px(7.)).cursor(ResizeUpDown),
            _ => strip.left_0().bottom_0().w_full().h(px(7.)).cursor(ResizeUpDown),
        };
        strip.on_mouse_down(MouseButton::Left, move |_, w, cx| {
            w.start_window_resize(edge);
            cx.stop_propagation();
        })
    })
}
