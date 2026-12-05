//! Root-mounted draft media overlay. Emits only UI intents; Root owns the live
//! draft, exact selection check, and any actual pending operation.
use std::{
    cell::Cell, collections::BTreeMap, rc::Rc,
    sync::{Arc, atomic::{AtomicU64, Ordering}}, time::Instant,
};

use gpui::{
    AnyElement, App, ClickEvent, Context, EventEmitter, FocusHandle,
    KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, RenderImage, Role, ScrollHandle,
    SharedString, Task, Window, div, img, point, prelude::*, px, rgb, rgba,
};
use gpui_base::{Button, Dialog, DialogBackdrop, DialogPopup};
use pion_native_dev::theme::NativePalette;
use pion_ui::animation::ScalarTransition;

use pion_native_dev::p4_models::panel_style::hover_tint;
use crate::{
    chat_view::{OverlayGlass, overlay_glass_layer}, controls::primary_activation,
    backend_media::DraftPreview, draft_media::{DraftMedia, DraftMediaItem},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MediaDialogAction {
    Preview(String),
    Reference(String),
    Remove(String),
}

/// `S` is Root's opaque selection snapshot (include a selection incarnation,
/// so A → B → A is distinct). Check it and the draft version against live
/// state before acting, then echo this receipt when settling the display.
#[derive(Clone)]
pub(crate) struct MediaDialogRequest<S> {
    snapshot: S,
    version: u64,
    action: MediaDialogAction,
    nonce: Rc<()>,
}

impl<S> MediaDialogRequest<S> {
    pub(crate) fn snapshot(&self) -> &S { &self.snapshot }
    pub(crate) fn media_version(&self) -> u64 { self.version }
    pub(crate) fn action(&self) -> &MediaDialogAction { &self.action }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Row { Image(usize), Reference(usize) }

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Control { Close, Preview(Row), Reference(Row), Remove(Row), Cancel, Confirm }

fn next_input_generation() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Default)]
struct Hover {
    observed: Rc<Cell<bool>>,
    hovered: bool,
    fade: ScalarTransition,
}

struct Open<S> {
    snapshot: S,
    version: u64,
    media: DraftMedia,
    nonempty: bool,
    focus: FocusHandle,
    close: FocusHandle,
    opener: Option<FocusHandle>,
    input: u64,
    armed: Option<(Control, Point<Pixels>, bool)>,
    delayed_preview: Option<(Row, Task<()>)>,
    controls: BTreeMap<Control, FocusHandle>,
    hover: BTreeMap<Control, Hover>,
    scroll: ScrollHandle,
    confirm: Option<Row>,
    pending: Option<MediaDialogRequest<S>>,
    preview: Option<(Row, Arc<RenderImage>)>,
    text_preview: Option<(Row, SharedString, bool)>,
    error: Option<SharedString>,
    reading: Option<Reading>,
}

struct Reading {
    title: SharedString,
    text: SharedString,
    truncated: bool,
}

impl<S> Open<S> {
    fn item(&self, row: Row) -> Option<&DraftMediaItem> {
        match row {
            Row::Image(i) => self.media.attachments.get(i),
            Row::Reference(i) => self.media.references.get(i),
        }
    }

    fn allows(&self, control: Control) -> bool {
        control == Control::Close || self.pending.as_ref().is_none_or(|request| {
            matches!(control, Control::Reference(_)) && matches!(request.action(), MediaDialogAction::Preview(_))
        })
    }

    fn invalidate_input(&mut self) {
        self.input = next_input_generation();
        self.armed = None;
        self.delayed_preview = None;
        self.hover.clear();
    }

    fn replace_preview(&mut self, preview: Option<(Row, Arc<RenderImage>)>, window: &mut Window) {
        if let Some((_, image)) = std::mem::replace(&mut self.preview, preview) {
            let _ = window.drop_image(image);
        }
    }
}

pub(crate) struct MediaDialog<S = u64> {
    current: Option<Open<S>>,
    glass: OverlayGlass,
    forced: bool,
    reduced_motion: bool,
    clock: Instant,
    reading_generation: u64,
}

impl<S: 'static> EventEmitter<MediaDialogRequest<S>> for MediaDialog<S> {}

impl<S: Clone + Eq + 'static> MediaDialog<S> {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>, forced: bool) -> Self {
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.reading_generation = this.reading_generation.wrapping_add(1);
                if this.reading_snapshot().is_some() {
                    this.retire(window, cx);
                    return;
                }
            }
            if let Some(open) = &mut this.current {
                if !window.is_window_active() {
                    open.pending = None;
                    open.text_preview = None;
                    open.replace_preview(None, window);
                    if open.confirm.take().is_some() && open.focus.contains_focused(window, cx) {
                        window.focus(&open.close, cx);
                    }
                    open.invalidate_input();
                }
                cx.notify();
            }
        }).detach();
        cx.observe_window_visibility(window, |this, _, window, cx| {
            if !window.is_visible() {
                this.reading_generation = this.reading_generation.wrapping_add(1);
                this.retire(window, cx);
            }
        }).detach();
        Self { current: None, glass: OverlayGlass::default(), forced, reduced_motion: false,
            clock: Instant::now(), reading_generation: 0 }
    }

    pub(crate) fn glass(&self) -> OverlayGlass { self.glass.clone() }
    pub(crate) fn is_open(&self) -> bool { self.current.is_some() }
    pub(crate) fn snapshot(&self) -> Option<&S> {
        self.current.as_ref().filter(|open| open.reading.is_none()).map(|open| &open.snapshot)
    }
    pub(crate) fn reading_snapshot(&self) -> Option<&S> {
        self.current.as_ref().filter(|open| open.reading.is_some()).map(|open| &open.snapshot)
    }
    /// Changes on hide or deactivation, even with no reading dialog open.
    pub(crate) fn reading_generation(&self) -> u64 { self.reading_generation }

    pub(crate) fn set_appearance(&mut self, forced: bool, reduced_motion: bool, cx: &mut Context<Self>) {
        if (self.forced, self.reduced_motion) != (forced, reduced_motion) {
            (self.forced, self.reduced_motion) = (forced, reduced_motion);
            if forced { self.glass.set(None); }
            if let Some(open) = &mut self.current { open.invalidate_input(); }
            cx.notify();
        }
    }

    /// Root admits only the visible chat's exact snapshot and handles any IME,
    /// competing modal or F12 panel before opening.
    pub(crate) fn open(&mut self, snapshot: S, version: u64, media: DraftMedia, nonempty: bool,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        if self.is_open() || !window.is_visible() || !window.is_window_active()
            || cx.has_active_drag() || gpui_base::active_focus_trap(window, cx).is_some()
        { return false; }
        let opener = window.focused(cx);
        let close = cx.focus_handle().tab_stop(true);
        window.focus(&close, cx);
        self.current = Some(Open {
            snapshot, version, media, nonempty, focus: cx.focus_handle(), close, opener,
            input: next_input_generation(), armed: None, delayed_preview: None, controls: BTreeMap::new(), hover: BTreeMap::new(),
            scroll: ScrollHandle::new(), confirm: None, pending: None, preview: None, text_preview: None, error: None, reading: None,
        });
        cx.notify();
        window.refresh();
        true
    }

    pub(crate) fn open_changelog(&mut self, snapshot: S, version: String, text: String, truncated: bool,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        self.open_reading(snapshot, format!("Pi SDK {version} · 更新日志").into(), text, truncated, window, cx)
    }

    /// Read-only body in the existing glass modal; no media actions or draft binding.
    pub(crate) fn open_reading(&mut self, snapshot: S, title: SharedString, text: String, truncated: bool,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        if !self.open(snapshot, 0, DraftMedia::default(), false, window, cx) { return false; }
        if let Some(open) = &mut self.current {
            open.reading = Some(Reading { title, text: text.into(), truncated });
        }
        true
    }

    /// Supply the new snapshot of media/emptiness after a draft edit. Version
    /// must advance for every relevant edit (including text-only changes).
    /// Retire instead when the owning selection changes or becomes ineligible.
    pub(crate) fn set_media(&mut self, snapshot: &S, version: u64, media: DraftMedia, nonempty: bool,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let Some(open) = self.current.as_mut().filter(|o| o.reading.is_none() && &o.snapshot == snapshot && version > o.version)
            else { return false; };
        if open.focus.contains_focused(window, cx) { window.focus(&open.close, cx); }
        open.version = version;
        open.media = media;
        open.nonempty = nonempty;
        open.confirm = None;
        open.pending = None;
        open.replace_preview(None, window);
        open.text_preview = None;
        open.error = None;
        open.controls.clear();
        open.invalidate_input();
        cx.notify();
        window.refresh();
        true
    }

    /// Confirms the receipt still belongs to this exact dialog request; Root
    /// separately checks its own live snapshot, version, membership and gates.
    pub(crate) fn is_current(&self, request: &MediaDialogRequest<S>) -> bool {
        self.current.as_ref().and_then(|open| open.pending.as_ref())
            .is_some_and(|p| Rc::ptr_eq(&p.nonce, &request.nonce))
    }

    /// A short display-only error; avoid sending raw transport diagnostics.
    pub(crate) fn set_error(&mut self, request: &MediaDialogRequest<S>, message: &str, cx: &mut Context<Self>) -> bool {
        if !self.is_current(request) { return false; }
        let open = self.settle(cx);
        open.scroll.set_offset(point(px(0.), px(0.)));
        open.error = Some(bounded(message, 160).into());
        true
    }

    /// Only bounded private snapshots reach the preview controls.
    pub(crate) fn set_preview(&mut self, request: &MediaDialogRequest<S>, preview: DraftPreview,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let MediaDialogAction::Preview(id) = request.action() else { return false; };
        if !self.is_current(request) { return false; }
        let open = self.settle(cx);
        open.scroll.set_offset(point(px(0.), px(0.)));
        match preview {
            DraftPreview::Image(image) => {
                let i = open.media.attachments.iter().position(|item| &item.id == id);
                let decoded = i.zip(render_thumbnail(image)).map(|(i, img)| (Row::Image(i), img));
                open.replace_preview(decoded, window);
                if open.preview.is_none() { open.error = Some("缩略图无效或预览失败。".into()); }
                open.preview.is_some()
            }
            DraftPreview::Text { text, truncated } => {
                open.text_preview = open.media.references.iter().position(|item| &item.id == id)
                    .map(|i| (Row::Reference(i), text.into(), truncated));
                open.text_preview.is_some()
            }
        }
    }

    fn settle(&mut self, cx: &mut Context<Self>) -> &mut Open<S> {
        let open = self.current.as_mut().expect("checked current request");
        open.pending = None;
        open.invalidate_input();
        cx.notify();
        open
    }

    /// User dismissal: restore the original opener only if this trap still
    /// owns focus. Root should call retire on route/dock/F12 ownership loss.
    pub(crate) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.current.as_mut().filter(|o| window.is_visible() && window.is_window_active()
            && o.focus.contains_focused(window, cx) && gpui_base::active_focus_trap(window, cx).as_ref() == Some(&o.focus))
            && let Some(opener) = open.opener.take()
        { window.focus(&opener, cx); }
        self.retire(window, cx);
    }

    /// Drop the UI, thumbnail and action admission without restoring focus or
    /// settling any operation that Root already dispatched.
    pub(crate) fn retire(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.glass.set(None);
        if let Some(mut open) = self.current.take() {
            open.replace_preview(None, window);
            cx.notify();
            window.refresh();
        }
    }

    fn owns_input(&self, input: u64, window: &Window, cx: &App) -> bool {
        self.current.as_ref().is_some_and(|o| o.input == input
            && window.is_visible() && window.is_window_active() && !cx.has_active_drag()
            && o.focus.contains_focused(window, cx)
            && gpui_base::active_focus_trap(window, cx).as_ref() == Some(&o.focus))
    }

    fn activate(&mut self, control: Control, window: &mut Window, cx: &mut Context<Self>) {
        if control == Control::Close { self.close(window, cx); return; }
        let Some(open) = self.current.as_mut().filter(|o| o.allows(control)) else { return; };
        let row = match control {
            Control::Cancel if open.confirm.take().is_some() => {
                window.focus(&open.close, cx);
                open.invalidate_input();
                cx.notify();
                return;
            }
            Control::Preview(row) | Control::Reference(row) if open.confirm.is_none() => row,
            Control::Remove(row) if open.confirm.is_none() && open.item(row).is_some() => {
                if open.nonempty {
                    open.confirm = Some(row);
                    open.scroll.set_offset(point(px(0.), px(0.)));
                    window.focus(&open.close, cx); // Never transfer focus to Confirm automatically.
                    open.invalidate_input();
                    cx.notify();
                    return;
                }
                row
            }
            Control::Confirm => {
                let Some(row) = open.confirm.take() else { return; };
                row
            }
            _ => return,
        };
        let Some(item) = open.item(row) else { return; };
        let action = match control {
            Control::Preview(_) => MediaDialogAction::Preview(item.id.clone()),
            Control::Reference(_) => MediaDialogAction::Reference(item.id.clone()),
            _ => MediaDialogAction::Remove(item.id.clone()),
        };
        let request = MediaDialogRequest { snapshot: open.snapshot.clone(), version: open.version, action, nonce: Rc::new(()) };
        if matches!(control, Control::Preview(_)) {
            open.replace_preview(None, window);
            open.text_preview = None;
        }
        open.error = None;
        open.pending = Some(request.clone());
        window.focus(&open.close, cx);
        open.invalidate_input();
        cx.notify();
        cx.emit(request);
    }

    fn delay_pointer_preview(&mut self, row: Row, input: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.current.as_mut() else { return; };
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.owns_input(input, window, cx) { this.activate(Control::Preview(row), window, cx); }
            });
        });
        open.delayed_preview = Some((row, task));
    }

    fn button(&mut self, control: Control, text: &'static str, name: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Button {
        let open = self.current.as_mut().expect("rendering open dialog");
        let focus = if control == Control::Close { open.close.clone() }
            else { open.controls.entry(control).or_insert_with(|| cx.focus_handle().tab_stop(true)).clone() };
        let disabled = !open.allows(control);
        let forced = self.forced;
        let c = if forced { NativePalette::Contrast } else { NativePalette::Tidal }.colors();
        let input = open.input;
        // GPUI stores pending key presses by element ID. Rotate that state with
        // input admission while preserving the separately tracked focus handles.
        let mut button = Button::new(gpui::ElementId::NamedInteger(
            format!("media-dialog-{control:?}").into(), input,
        ))
            .track_focus(&focus).accessibility_label(name).h(px(32.)).px_3().flex_none().rounded(px(8.))
            .border_0().when(forced, |b| b.border_1().border_color(rgb(c.border)).bg(rgb(c.panel)))
            .text_color(rgb(c.text)).text_size(px(12.))
            .focus_visible(|s| s.underline())
            .styles(|s| s.disabled(|s| s.opacity(if forced { 1. } else { 0.45 })))
            .disabled(disabled).child(text);
        if disabled || !window.is_window_active() { return button; }
        button = button.cursor_pointer();
        button = button.capture_any_mouse_down(cx.listener(move |this, event: &MouseDownEvent, window, cx| {
            if !this.owns_input(input, window, cx) {
                window.prevent_default(); cx.stop_propagation(); return;
            }
            if let Some(open) = &mut this.current {
                let delayed = open.delayed_preview.take();
                let double = delayed.is_some_and(|(row, _)| control == Control::Preview(row) && event.click_count == 2);
                open.armed = (event.button == MouseButton::Left).then_some((control, event.position, double));
            }
        })).on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            cx.stop_propagation();
            if !this.owns_input(input, window, cx) { return; }
            let armed = this.current.as_mut().and_then(|o| o.armed.take());
            if !primary_activation(event) { return; }
            match event {
                ClickEvent::Mouse(click) => {
                    let Some((pressed, position, double)) = armed else { return; };
                    if pressed != control || position != click.down.position { return; }
                    if let Control::Preview(row) = control {
                        if double { this.activate(Control::Reference(row), window, cx); }
                        else if click.down.click_count == 1 { this.delay_pointer_preview(row, input, window, cx); }
                        return;
                    }
                    if click.down.click_count != 1 { return; }
                }
                ClickEvent::Keyboard(_) if !focus.is_focused(window) => return,
                ClickEvent::Touch(tap) if tap.long_press || (control == Control::Confirm && tap.tap_count != 1) => return,
                _ => {}
            }
            this.activate(control, window, cx);
        }));
        if forced { return button.hover(move |s| s.bg(rgb(c.raised))); }
        if self.reduced_motion || cx.reduce_motion() { return button.hover(|s| s.bg(hover_tint(0.23))); }
        let hover = open.hover.entry(control).or_default();
        let now = self.clock.elapsed().as_secs_f64();
        let hovered = hover.observed.get();
        if hovered != hover.hovered {
            hover.fade.retarget(now, if hovered { 1. } else { 0. }, if hovered { 0.160 } else { 0.220 });
            hover.hovered = hovered;
        }
        let tint = hover_tint(hover.fade.sample(now) * 0.23);
        if hover.fade.active(now) { window.request_animation_frame(); }
        let observed = hover.observed.clone();
        button.bg(tint).on_hover(cx.listener(move |_, over: &bool, _, cx| {
            if observed.replace(*over) != *over { cx.notify(); }
        }))
    }

    /// Mount once outside dock/scroll clips. Root should let the overlay own
    /// modal keys (including swallowing F12 in its global keystroke bridge).
    pub(crate) fn render_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !window.is_visible() { self.retire(window, cx); }
        let Some(open) = &self.current else { self.glass.set(None); return None; };
        let input = open.input;
        let trap = open.focus.clone();
        let viewport = window.viewport_size();
        let width = (viewport.width - px(32.)).max(px(0.)).min(px(560.));
        let height = (viewport.height - px(32.)).max(px(0.)).min(px(580.));
        let corner = 18_f32.min(f32::from(width.min(height)) / 2.);
        let mut popup = DialogPopup::new().relative().w(width).max_h(height).rounded(px(corner)).overflow_hidden()
            .flex().flex_col().text_color(rgb(if self.forced { 0xffffff } else { 0xe8f4f5 }));
        if self.forced {
            self.glass.set(None);
            popup = popup.bg(rgb(0x000000)).border_1().border_color(rgb(0xffffff));
        } else {
            popup = popup.child(overlay_glass_layer(&self.glass, corner));
        }
        let pending = open.pending.is_some();
        let error = open.error.clone();
        let confirm = open.confirm.and_then(|r| open.item(r).map(|item| row_label(r, item)));
        let preview = open.preview.as_ref().and_then(|(r, image)| open.item(*r).map(|i| (row_label(*r, i), image.clone())));
        let text_preview = open.text_preview.as_ref().and_then(|(r, text, truncated)|
            open.item(*r).map(|i| (row_label(*r, i), text.clone(), *truncated)));
        let rows: Vec<_> = open.media.attachments.iter().enumerate().map(|(i, item)| (Row::Image(i), item))
            .chain(open.media.references.iter().enumerate().map(|(i, item)| (Row::Reference(i), item)))
            .map(|(row, item)| (row, row_label(row, item))).collect();
        let scroll = open.scroll.clone();
        let reading = open.reading.as_ref().map(|r| (r.title.clone(), r.text.clone(), r.truncated));
        let title = reading.as_ref().map_or_else(|| SharedString::from("草稿附件与引用"), |r| r.0.clone());
        let close = self.button(Control::Close, "关闭", format!("关闭{title}").into(), window, cx);
        let mut body = div().id("media-dialog-body").min_h(px(0.)).flex().flex_col().gap_2()
            .overflow_y_scroll().track_scroll(&scroll);
        if let Some((_, text, truncated)) = reading {
            body = body.child(div().flex_none().min_w_0().whitespace_normal().text_size(px(13.)).child(text));
            if truncated { body = body.child(div().flex_none().child("仅显示正文开头（达到显示上限）。")); }
        } else if let Some(label) = confirm {
            let cancel = self.button(Control::Cancel, "取消", "取消移除".into(), window, cx);
            let confirm = self.button(Control::Confirm, "确认移除", format!("确认移除 {label}").into(), window, cx);
            body = body.child(div().child("草稿含正文。确认移除？请核对正文中的引用和图像编号。"))
                .child(div().truncate().child(label)).child(div().flex().gap_2().child(cancel).child(confirm));
        } else {
            if pending { body = body.child("处理中…"); }
            if let Some(error) = error { body = body.child(div().truncate().child(error)); }
            if let Some((label, image)) = preview {
                let size = image.size(0);
                let max_h = (f32::from(height) * 0.5).min(280.);
                let max_w = (f32::from(width) - 36.).max(0.);
                let scale = 1_f32.min(max_w / size.width.0 as f32).min(max_h / size.height.0 as f32);
                body = body.child(div().flex_none().truncate().child(format!("预览 · {label}")))
                    .child(img(image).flex_none().w(px(size.width.0 as f32 * scale)).h(px(size.height.0 as f32 * scale)));
            }
            if let Some((label, text, truncated)) = text_preview {
                body = body.child(div().flex_none().truncate().child(format!("快照预览 · {label}")))
                    .child(div().flex_none().min_w_0().whitespace_normal().text_size(px(13.)).child(text));
                if truncated { body = body.child("仅显示快照开头（达到显示上限）。"); }
            }
            if rows.is_empty() { body = body.child("当前草稿没有附件或文件引用"); }
            for (row, label) in rows {
                let remove = self.button(Control::Remove(row), "移除", format!("移除 {label}").into(), window, cx);
                let preview = self.button(Control::Preview(row), "预览", format!("预览 {label}").into(), window, cx);
                let reference = self.button(Control::Reference(row), "引用", format!("引用 {label}").into(), window, cx);
                body = body.child(div().flex_none().flex().items_center().gap_2()
                    .child(div().min_w_0().flex_1().truncate().child(label)).child(preview).child(reference).child(remove));
            }
        }
        popup = popup.child(div().id("media-dialog-content").min_h(px(0.)).p(px(16.)).flex().flex_col().gap_2()
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if !(matches!(key, "escape" | "f12") || (event.is_held && matches!(key, "enter" | "space"))) { return; }
                cx.stop_propagation();
                window.prevent_default();
                if key == "escape" && !event.is_held && this.owns_input(input, window, cx) {
                    if this.current.as_ref().is_some_and(|o| o.confirm.is_some()) { this.activate(Control::Cancel, window, cx); }
                    else { this.close(window, cx); }
                }
            }))
            .child(div().flex_none().flex().items_center().justify_between().gap_2()
                .child(div().id("media-dialog-title").role(Role::Heading).min_w_0().truncate().child(title))
                .child(close))
            .child(body));
        let scrim = div().id("media-dialog-scrim").size_full().occlude()
            .bg(rgba(if self.forced { 0x00000000 } else { 0x0000000e }))
            .on_scroll(|_, window, cx| { window.prevent_default(); cx.stop_propagation(); });
        Some(Dialog::new(cx).focus_handle(trap).layer(1, true)
            .close_on_escape(false).close_on_backdrop_press(false).on_ok(|_, _, _| false)
            .backdrop(DialogBackdrop::new().size_full().child(scrim)).popup(popup).into_any_element())
    }
}

fn row_label(row: Row, item: &DraftMediaItem) -> String {
    let (kind, i) = match row { Row::Image(i) => ("图像", i), Row::Reference(i) => ("引用", i) };
    format!("{kind} {} · {}", i + 1, bounded(&item.name, 72))
}

fn bounded(s: &str, max: usize) -> String {
    let mut chars = s.chars();
    let mut text: String = chars.by_ref().take(max).map(|c| {
        if c.is_control() || matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}') { ' ' }
        else { c }
    }).collect();
    if chars.next().is_some() { text.push('…'); }
    text
}

// GPUI's atlas expects BGRA; the checked private thumbnail decodes to RGBA.
fn render_thumbnail(preview: pion_native_dev::private_preview::MediaPreview) -> Option<Arc<RenderImage>> {
    let pion_native_dev::private_preview::MediaPreview { width, height, mut rgba } = preview;
    if !(1..=512).contains(&width) || !(1..=512).contains(&height)
        || rgba.len() != (width * height * 4) as usize { return None; }
    for pixel in rgba.chunks_exact_mut(4) { pixel.swap(0, 2); }
    let buffer = image::RgbaImage::from_raw(width, height, rgba)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
}
