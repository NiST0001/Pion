//! The active editor owns the list; only an individual preview or removal confirmation is modal.
use super::*;
use crate::{controls::StatusHint, media_dialog::MediaDialogAction as Action, p4_models::panel_style, theme::NativePalette};
use gpui::{ClickEvent, MouseDownEvent};

pub(super) const HEIGHT: f32 = 60.;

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
            .flex().items_center().gap(px(10.)).px(px(22.)).overflow_x_scroll();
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
                    .h(px(44.)).w(px(if kind == "preview" { 46. } else { 26. })).flex_none().rounded(px(8.)).text_size(px(20.))
                    .focus_visible(|s| s.underline()).when(enabled, |b| b.cursor_pointer())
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
                    chip.child(button.relative().text_color(ink.blend(rgb(0xff3020).opacity(gain)))
                        .when(gain > 0., |b| b.child(gpui::canvas(move |bounds, window, _| {
                            let center = panel_style::projected_icon(bounds).center();
                            crate::controls::content_glass::light(window, center, None, 12., gain * 1.8, [1., 0.012, 0.006]);
                        }, |_, _, _, _| {}).absolute().inset_0().size_full())).child("×"))
                } else if let Some(thumbnail) = image.clone() {
                    chip.child(button.child(gpui::img(thumbnail).size(px(40.)).rounded(px(7.)).object_fit(gpui::ObjectFit::Contain)))
                } else {
                    chip.child(button.text_color(ink).child(if i < media.attachments.len() { "▧" } else { "▤" }))
                };
            }
            strip = strip.child(panel_style::Projected(chip));
        }
        let (listener, witness) = crate::controls::wheel_boundary(self.chat.history_scroll_handoff());
        Some(div().relative().w_full().flex_none().child(listener).child(strip).child(witness))
    }
}
