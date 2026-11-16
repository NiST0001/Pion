//! Local-only composer overlay. The host paints the glass beneath `bounds`.

use std::{cell::RefCell, rc::Rc};

use gpui::{
    canvas, div, prelude::*, px, rgb, Bounds, Context, Entity, EntityInputHandler,
    MouseButton, Pixels, Subscription, Window,
};
use gpui_base::{Button, input::{InputEditorStyle, InputEvent, Textarea, TextareaState}};
use crate::{controls::{ButtonGeometry, ControlIcon, GlassButtonState, control_icon, paint_icon}, system::file_picker::{Picker, PickerOutcome}};

pub type AttachmentControl = Rc<RefCell<GlassButtonState>>;

/// Logical-pixel bounds in the GPUI window's coordinate space, populated during prepaint.
pub type ComposerBounds = Rc<RefCell<Option<Bounds<Pixels>>>>;

const COMPOSER_SCALE: f32 = 1.5;

fn composer_px(base: f32) -> Pixels {
    px(base * COMPOSER_SCALE)
}

pub struct ComposerView {
    input: Entity<TextareaState>,
    bounds: ComposerBounds,
    text_bounds: ComposerBounds,
    attachment: AttachmentControl,
    picker: Picker,
    forced_colors: bool,
    panel_open: bool,
    _subscription: Subscription,
}

impl ComposerView {
    /// Call `gpui_base::init` once before constructing the view.
    pub fn new(window: &mut Window, cx: &mut Context<Self>, bounds: ComposerBounds, text_bounds: ComposerBounds, attachment: AttachmentControl, picker: Picker, forced_colors: bool) -> Self {
        let input = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .placeholder("写点什么")
                .auto_grow(1, 6)
                .submit_on_enter(true);
            let foreground = if forced_colors { rgb(0xffffff) } else { rgb(0xe8f4f5) }.into();
            state.set_editor_style(InputEditorStyle {
                foreground,
                muted_foreground: if forced_colors { rgb(0xffffff) } else { rgb(0xa9babc) }.into(),
                selection: if forced_colors { rgb(0x005fcc) } else { rgb(0x496d80) }.into(),
                caret: foreground,
                ..Default::default()
            });
            state
        });
        let subscription = cx.subscribe_in(&input, window, |_, input, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { shift: false, secondary: false } = event {
                // Query the editor's actual marked range; preserve an active IME composition.
                let composing = input.update(cx, |state, cx| state.marked_text_range(window, cx).is_some());
                if !composing {
                    eprintln!("[pion-native] send disabled; local draft retained");
                }
            }
        });
        Self { input, bounds, text_bounds, attachment, picker, forced_colors, panel_open: false, _subscription: subscription }
    }

    fn select_attachment(&mut self, _: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel_open { return; }
        let Some(id) = self.picker.borrow_mut().start(cx) else { return; };
        self.attachment.borrow_mut().selection_started();
        let picker = self.picker.clone();
        let attachment = self.attachment.clone();
        cx.spawn_in(window, async move |this, cx| {
            std::future::poll_fn(|task| picker.borrow_mut().poll(id, task, false)).await;
            if picker.borrow().closing() { return; }
            match picker.borrow().outcome(id) {
                Some(PickerOutcome::Selected(_) | PickerOutcome::Cancelled) => attachment.borrow_mut().selection_finished(),
                Some(PickerOutcome::Unknown(_)) => eprintln!("[pion-native] file chooser reply unknown; original request retained"),
                None => return,
            }
            let _ = this.update_in(cx, |_, window, cx| {
                // Preserve the current focus: a chooser response carries no new focus intent.
                cx.notify();
                window.refresh();
            });
        }).detach();
        cx.notify();
        window.refresh();
    }

    fn handle_local_submit(&mut self, _: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let composing = self.input.update(cx, |state, cx| state.marked_text_range(window, cx).is_some());
        if !composing {
            eprintln!("[pion-native] send disabled; local draft retained");
        }
    }
}

impl Render for ComposerView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bounds = self.bounds.clone();
        let text_bounds = self.text_bounds.clone();
        let attachment_geometry = self.attachment.clone();
        let frame = self.attachment.borrow().frame;
        let button_size = composer_px(38.);
        div()
            .w_full()
            .max_w(composer_px(1140.))
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .w_full()
                    .min_h(composer_px(68.))
                    .rounded_full()
                    .when(self.forced_colors, |element| {
                        element.border_1().border_color(rgb(0xffffff))
                    })
                    .flex()
                    .items_center()
                    .gap(composer_px(16.))
                    .px(composer_px(16.))
                    .py(composer_px(10.))
                    .child(
                        canvas(move |measured, _, _| *bounds.borrow_mut() = Some(measured), |_, _, _, _| {})
                            .absolute().inset_0().size_full(),
                    )
                    .child(
                        div().relative().size(button_size).flex_none().child(
                            Button::new("composer-attachment").disabled(self.panel_open || self.picker.borrow().is_busy())
                                .absolute().inset_0().size_full().rounded_full()
                                .when(self.forced_colors, |button| button.border_1().border_color(rgb(0xffffff)))
                                .focus_visible(|style| style.border_2().border_color(rgb(0xffffff)))
                                .flex().items_center().justify_center()
                                .cursor_pointer().accessibility_label("选择本地附件（仅本地）")
                                .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                                    let mut control = this.attachment.borrow_mut();
                                    control.hover(*hovered && !this.panel_open);
                                    if !*hovered { control.release(); }
                                    cx.notify();
                                    window.refresh();
                                }))
                                .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                                    if this.panel_open || this.picker.borrow().is_busy() || this.picker.borrow().closing() { return; }
                                    this.attachment.borrow_mut().press();
                                    cx.notify(); window.refresh();
                                }))
                                .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &gpui::MouseUpEvent, window, cx| {
                                    this.attachment.borrow_mut().release(); cx.notify(); window.refresh();
                                }))
                                .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _: &gpui::MouseUpEvent, window, cx| {
                                    this.attachment.borrow_mut().release(); cx.notify(); window.refresh();
                                }))
                                .on_click(cx.listener(Self::select_attachment)),
                        ).child(
                            canvas(move |measured, _, _| {
                                let geometry = ButtonGeometry::new(measured, composer_px(24.), frame);
                                attachment_geometry.borrow_mut().geometry = Some(geometry);
                                geometry
                            }, |_, geometry, window, _| {
                                paint_icon(ControlIcon::Plus, geometry.icon, geometry.frame.rotation, geometry.frame.scale, window);
                            }).absolute().inset_0().size_full(),
                        ),
                    )
                    .child(div().w(composer_px(1.)).h(composer_px(24.)).flex_none().bg(rgb(0x9baeb0)))
                    .child(
                        div().relative().flex_1().min_w(px(0.)).text_size(composer_px(16.))
                            .text_color(rgb(0xe8f4f5))
                            .child(canvas(move |measured, _, _| *text_bounds.borrow_mut() = Some(measured), |_, _, _, _| {})
                                .absolute().inset_0().size_full())
                            .child(Textarea::new(&self.input)),
                    )
                    .child(
                        Button::new("composer-send").disabled(self.panel_open)
                            .size(composer_px(44.)).flex_none().rounded_full()
                            .bg(if self.forced_colors { rgb(0x000000) } else { rgb(0xdcb98a) })
                            .when(self.forced_colors, |button| button.border_1().border_color(rgb(0xffffff)))
                            .focus_visible(|style| style.border_2().border_color(rgb(0x005fcc)))
                            .flex().items_center().justify_center()
                            .text_color(rgb(0xffffff))
                            .cursor_pointer().accessibility_label("发送（待接入）")
                            .on_click(cx.listener(Self::handle_local_submit))
                            .child(control_icon(composer_px(25.), ControlIcon::ArrowUp)),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn composer_has_no_status_row_and_keeps_picker_completion() {
        let source = include_str!("composer_view.rs").split("#[cfg(test)]").next().unwrap();
        assert!(!source.contains("notice"));
        assert!(!source.contains("已取消选择"));
        assert!(source.contains("PickerOutcome::Selected(_) | PickerOutcome::Cancelled"));
        assert!(source.contains("attachment.borrow_mut().selection_finished()"));
        assert!(source.contains("file chooser reply unknown; original request retained"));
    }

    #[test]
    fn composer_layout_uses_one_and_half_scale() {
        for (base, expected) in [(1140.0, 1710.0), (68.0, 102.0), (16.0, 24.0), (38.0, 57.0), (44.0, 66.0)] {
            assert_eq!(f32::from(composer_px(base)), expected);
        }
    }
}

/// Full-window transparent layout; the composer entity stays alive across renders.
/// The host can wrap this view and attach its own event handlers to the wrapper;
/// this view reserves no F12 or tuning-panel bindings.
pub struct MainView {
    composer: Entity<ComposerView>,
}

impl MainView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, bounds: ComposerBounds, text_bounds: ComposerBounds, attachment: AttachmentControl, picker: Picker, forced_colors: bool) -> Self {
        let composer = cx.new(|cx| ComposerView::new(window, cx, bounds, text_bounds, attachment, picker, forced_colors));
        composer.update(cx, |view, cx| view.input.update(cx, |input, cx| input.focus(window, cx)));
        Self { composer }
    }
    pub fn set_panel_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |view, cx| {
            view.panel_open = open;
            if open {
                let mut control = view.attachment.borrow_mut();
                control.hover(false); control.cancel_press();
            }
            let restore_focus = !open && !view.picker.borrow().is_busy();
            view.input.update(cx, |input, cx| {
                input.set_disabled(open, cx);
                if restore_focus { input.focus(window, cx); }
            });
            cx.notify();
        });
    }
}

impl Render for MainView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().flex().flex_col().justify_end().items_center()
            .px(px(24.)).pb(px(24.))
            .child(self.composer.clone())
    }
}
