//! The active editor owns the list. Preview opens a dialog; removal edits the current draft.
use pion_native_dev::scroll::SmoothViewport;
use super::*;
use crate::{controls::StatusHint, media_dialog::MediaDialogAction as Action, p4_models::panel_style, theme::NativePalette};
use gpui::{ClickEvent, MouseDownEvent};

pub(super) const HEIGHT: f32 = 60.;

/// Project the two strokes once, before both the optical and foreground draws.
fn remove_mark(gain: f32, ink: gpui::Rgba) -> impl IntoElement {
    const STROKE: f32 = 1.9;
    canvas(move |bounds, window, _| {
        let face = panel_style::projected_icon(bounds);
        let c = face.center();
        let (dx, dy) = (face.size.width * 0.3, face.size.height * 0.3);
        let arms = [dy, -dy].map(|y| (point(c.x - dx, c.y - y), point(c.x + dx, c.y + y)));
        if gain > 0. {
            for (a, b) in arms {
                crate::controls::content_glass::light(window, a, Some(b), STROKE, gain * 1.25, [1., 0.012, 0.006]);
            }
        }
        arms
    }, move |_, arms, window, _| {
        let red = rgb(0xff392d);
        let stroke = |width, color: gpui::Rgba, window: &mut Window| {
            let mut path = gpui::PathBuilder::stroke(px(width));
            for (a, b) in arms {
                path.move_to(a);
                path.line_to(b);
            }
            if let Ok(path) = path.build() { window.paint_path(path, color); }
        };
        if gain > 0. {
            stroke(6., red.opacity(0.12 * gain), window);
            stroke(3.8, red.opacity(0.30 * gain), window);
        }
        stroke(STROKE, ink.blend(red.opacity(gain)), window);
    }).size(px(20.)).flex_none()
}

#[cfg(test)]
#[test]
fn remove_strokes_share_the_lifted_face_and_retire_with_lighting() {
    use crate::controls::content_glass;
    use gpui::{AnyWindowHandle, Render, WindowOptions};
    use pion_raytrace_lab::ui_material::UiLightShape;
    struct Chip(content_glass::Frame);
    impl Render for Chip {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let remove = Button::new("remove").w(px(26.)).h(px(44.)).child(remove_mark(1., rgb(0xffffff)));
            let chip = div().relative().w(px(80.)).h(px(52.)).flex().items_center().justify_end().pr(px(4.))
                .child(content_glass::floating(13., 1., true)).child(remove);
            content_glass::collect(div().p(px(32.)).child(panel_style::Projected(chip).with_images()), self.0.clone(), true)
        }
    }
    gpui_platform::headless().run(|cx| {
        let frame = content_glass::Frame::default();
        let win = cx.open_window(WindowOptions::default(), |_, cx| cx.new(|_| Chip(frame.clone()))).unwrap();
        AnyWindowHandle::from(win).update(cx, |_, window, cx| {
            frame.borrow_mut().lighting = true;
            window.refresh();
            window.draw(cx).clear(cx);
            {
                let snapshot = frame.borrow();
                let face = snapshot.surfaces[0].0.surface;
                assert!(snapshot.poses[0].1.lifted());
                assert_eq!(snapshot.lights.len(), 2);
                for (i, lamp) in snapshot.lights.iter().enumerate() {
                    let UiLightShape::Segment { end, stroke } = lamp.shape else { panic!("expected an arm") };
                    assert!(end[0] > lamp.center[0] && stroke < 3.);
                    assert_eq!(end[1] > lamp.center[1], i == 0);
                    // The 26 px remove slot is flush with the right padding of the 80 px chip.
                    let x = face.x + face.width * (63. / 80.);
                    assert!((lamp.center[0] + end[0] - 2. * x).abs() < 0.001);
                    assert!((lamp.center[1] + end[1] - 2. * face.y - face.height).abs() < 0.001);
                }
            }
            frame.borrow_mut().lighting = false;
            window.refresh();
            window.draw(cx).clear(cx);
            assert!(frame.borrow().lights.is_empty());
        }).unwrap();
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}

#[derive(Clone)]
pub(crate) struct MediaClick {
    pub selection: u64,
    pub version: u64,
    pub action: Action,
}
impl gpui::EventEmitter<MediaClick> for MainView {}

impl MainView {
    fn emit_media_click(&mut self, event: MediaClick, epoch: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer.update(cx, |view, cx| view.editor.revision.get() == event.version
            && view.can_select_attachment(Some(epoch), window, cx)) {
            cx.emit(event);
        }
    }

    pub(crate) fn missing_thumbnail(&self, cx: &App) -> Option<String> {
        let view = self.composer.read(cx);
        if view.model_search.is_some() || view.editor_backend().is_none() { return None; }
        view.editor.media.attachments.iter().find(|a| !self.thumbnails.contains_key(&a.id)).map(|a| a.id.clone())
    }

    pub(crate) fn adopt_thumbnail(&mut self, event: crate::backend_media::MediaEvent, cx: &mut Context<Self>) {
        use crate::backend_media::{MediaEvent, DraftPreview};
        let MediaEvent::Preview { context, id, result } = event else { return };
        let view = self.composer.read(cx);
        if view.active_backend_route() != Some(&context.selection.route)
            || !view.editor.media.attachments.iter().any(|item| item.id == id) { return; }
        let image = match result {
            Ok(DraftPreview::Image(image)) => crate::media_dialog::render_thumbnail(image),
            _ => None,
        };
        self.thumbnails.insert(id, image);
        cx.notify();
    }

    pub(super) fn media_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let view = self.composer.read(cx);
        if !self.thumbnails.is_empty() {
            let ids: std::collections::HashSet<_> = view.editor.media.attachments.iter().map(|a| &a.id).collect();
            self.thumbnails.retain(|id, image| {
                if ids.contains(id) { return true; }
                if let Some(image) = image.take() { let _ = window.drop_image(image); }
                false
            });
        }
        if view.model_search.is_some() || view.editor_backend().is_none() || view.editor.media.is_empty() { return None; }
        let (epoch, version) = (view.backend_media_epoch, view.editor.revision.get());
        let selection = view.backend_media_scope().map(|(_, revision)| revision);
        let enabled = selection.is_some() && !view.blocked && !view.editor_frozen();
        let media = view.editor.media.clone();
        let forced = self.forced_colors;
        let palette = if forced { NativePalette::Contrast } else { NativePalette::DivisionDark };
        let mut strip = div().id("composer-files").w_full().min_w_0().h(px(HEIGHT)).flex_none()
            .flex().items_center().gap(px(10.)).px(px(22.)).smooth_x(window, cx, None);
        for (i, item) in media.attachments.iter().chain(&media.references).enumerate() {
            let label = if i < media.attachments.len() { format!("图像 {} · {}", i + 1, item.name) } else { item.name.clone() };
            let image = self.thumbnails.get(&item.id).and_then(|image| image.clone());
            let chip_key = ElementId::NamedInteger(format!("draft-chip-{}", item.id).into(), epoch);
            let chip = div().id(chip_key.clone()).relative().h(px(52.)).flex_none().flex().items_center().rounded(px(13.)).px_1();
            let (chip, lift) = panel_style::feedback(chip, chip_key, epoch, enabled, palette, window, cx);
            let mut chip = chip.when(!forced, |d| d.child(crate::controls::content_glass::floating(13., lift, true)))
                .when(forced, |d| d.border_1().border_color(rgb(0xffffff)));
            for (kind, hint, action) in [
                ("preview", "单击预览，双击引用", Action::Preview(item.id.clone())),
                ("remove", "移除", Action::Remove(item.id.clone())),
            ] {
                let key = ElementId::NamedInteger(format!("draft-{kind}-{}", item.id).into(), epoch);
                let tip: gpui::SharedString = format!("{hint} · {label}").into();
                let event = MediaClick { selection: selection.unwrap_or_default(), version, action };
                let button = Button::new(key.clone()).disabled(!enabled).accessibility_label(tip.clone())
                    .tooltip(move |_, cx| cx.new(|_| StatusHint(tip.clone(), forced)).into())
                    .h(px(44.)).w(px(if kind == "preview" { 46. } else { 26. })).flex_none().rounded(px(8.))
                    .focus_visible(|s| s.border_1().border_color(rgb(0xffffff)))
                    .when(enabled && (forced || cx.reduce_motion()), |b| b.hover(|s| s.border_1().border_color(rgb(0xffffff))))
                    .when(enabled, |b| b.cursor_pointer())
                    .capture_any_mouse_down(cx.listener(|this, e: &MouseDownEvent, window, _| {
                        window.prevent_default(); // Keep the text selection and IME owner.
                        if e.click_count != 2 { this.media_click = None; }
                    }))
                    .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                        if !enabled || !primary_activation(click) { return; }
                        let mut event = event.clone();
                        let pending = this.media_click.take();
                        if let (Action::Preview(id), ClickEvent::Mouse(mouse)) = (&event.action, click) {
                            if mouse.down.click_count == 1 {
                                let id = id.clone();
                                let task = cx.spawn_in(window, async move |this, cx| {
                                    cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
                                    let _ = this.update_in(cx, |this, window, cx| this.emit_media_click(event, epoch, window, cx));
                                });
                                this.media_click = Some((id, task));
                                return;
                            }
                            if mouse.down.click_count != 2 || !pending.is_some_and(|(old, _)| old == *id) { return; }
                            event.action = Action::Reference(id.clone());
                        }
                        this.emit_media_click(event, epoch, window, cx);
                    }));
                let ink = rgb(if forced { 0xffffff } else { 0xe6ded5 });
                chip = if kind == "remove" {
                    let (button, gain) = panel_style::feedback(button, key, epoch, enabled, palette, window, cx);
                    chip.child(button.child(remove_mark(gain, ink)))
                } else if let Some(thumbnail) = image.clone() {
                    // Leave the 46 × 44 hit slot in place. The crop fills the chip up to a 2 px inset.
                    chip.child(button.relative().child(crate::controls::media_thumbnail(thumbnail)
                        .absolute().left(px(-1.)).top(px(-2.))))
                } else {
                    chip.child(button.text_size(px(28.)).text_color(ink).child(if i < media.attachments.len() { "▧" } else { "▤" }))
                };
            }
            strip = strip.child(panel_style::Projected(chip).with_images());
        }
        let (listener, witness) = crate::controls::wheel_boundary(self.chat.history_scroll_handoff());
        Some(div().relative().w_full().flex_none().child(listener).child(strip).child(witness))
    }
}
