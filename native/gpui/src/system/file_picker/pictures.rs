//! Only visible cells own image slots. Decode one local file at a time and
//! favor the picture being inspected over the remaining thumbnails.
use super::{browser::Browser, directory::Entry, panel::name};
use gpui::{AnyElement, Context, Div, ObjectFit, RenderImage, Task, WeakEntity, Window, div, prelude::*, px, rgb};
use pion_native_dev::{image_attachment::image_attachment_mime, jpeg_preview_worker::decode_still, private_preview::MediaPreview};
use std::{collections::VecDeque, path::Path, rc::Rc, sync::Arc};

#[derive(Clone)]
pub(super) struct Picture {
    pub pixels: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
}

type Slot = Option<Result<Picture, ()>>;

struct Request {
    owner: u64,
    path: Arc<Path>,
    side: u32,
    slot: WeakEntity<Slot>,
}

#[derive(Default)]
pub(super) struct Loader {
    queue: VecDeque<Request>,
    pub worker: Option<Task<()>>,
}

pub(super) fn image_file(path: &Path) -> bool {
    path.file_name().and_then(|n| n.to_str()).and_then(image_attachment_mime)
        .is_some_and(|mime| !matches!(mime, "image/avif" | "image/heic"))
}

pub(super) fn decode(path: &Path, side: u32) -> Option<Picture> {
    decode_bytes(&std::fs::read(path).ok()?, side)
}

pub(super) fn decode_bytes(bytes: &[u8], side: u32) -> Option<Picture> {
    let mut image = decode_still(bytes).ok()?;
    let (width, height) = (image.width(), image.height());
    if width.max(height) > side { image = image.thumbnail(side, side); }
    let rgba = image.into_rgba8();
    let preview = MediaPreview { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() };
    let pixels = Arc::new(RenderImage::new([image::Frame::new(preview.into_bgra()?)]));
    Some(Picture { pixels, width, height })
}

impl Browser {
    pub(super) fn image_path(&self) -> Option<&Path> {
        let entry = self.dir.entry(self.dir.cursor?);
        (!entry.folder && image_file(&entry.path)).then_some(&entry.path)
    }

    fn load_picture(&self, path: &Path, side: u32, window: &mut Window, cx: &mut Context<Self>) -> Slot {
        let owner = self.picker.borrow().pending()?.0;
        let key: Arc<Path> = path.into();
        window.with_element_namespace(format!("picker-image-{owner}-{}-{side}", self.views.image_revision), |window| {
            window.use_keyed_state(key.clone(), cx, |window, cx: &mut Context<Slot>| {
                cx.on_release_in(window, |slot, window, _| {
                    if let Some(Ok(image)) = slot.take() { let _ = window.drop_image(image.pixels); }
                }).detach();
                let request = Request { owner, path: key, side, slot: cx.weak_entity() };
                let mut picker = self.picker.borrow_mut();
                let loader = &mut picker.pictures;
                if side >= 512 { loader.queue.push_front(request); } else { loader.queue.push_back(request); }
                if loader.worker.as_ref().is_none_or(Task::is_ready) {
                    let picker = Rc::downgrade(&self.picker);
                    loader.worker = Some(cx.spawn(async move |_, cx| {
                        while let Some(picker) = picker.upgrade() {
                            let request = {
                                let mut picker = picker.borrow_mut();
                                let Some(request) = picker.pictures.queue.pop_front() else { break };
                                if picker.pending().map(|(id, _)| id) != Some(request.owner) || request.slot.upgrade().is_none() { continue; }
                                request
                            };
                            let Request { path, side, slot, .. } = request;
                            let result = cx.background_executor().spawn(async move { decode(&path, side) }).await;
                            let _ = slot.update(cx, |slot, cx| { *slot = Some(result.ok_or(())); cx.notify(); });
                        }
                    }));
                }
                None
            }).read(cx).clone()
        })
    }

    pub(super) fn entry_art(&self, entry: &Entry, grid: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.preview.is_none() && !entry.folder && image_file(&entry.path)
            && let Some(Ok(image)) = self.load_picture(&entry.path, if grid { 256 } else { 72 }, window, cx) {
            return crate::controls::media_thumbnail(image.pixels).size_full().rounded(px(5.)).object_fit(ObjectFit::Contain).into_any_element();
        }
        if grid { crate::sidebar::sized_entry_icon(entry.folder, 58. * self.views.factor()) }
        else if self.preview.is_none() && self.views.scale != 0 { crate::sidebar::sized_entry_icon(entry.folder, 22. * self.views.factor()) }
        else { crate::sidebar::entry_icon(entry.folder) }
    }

    pub(super) fn picture(&self, path: &Path, enlarged: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut frame = div().size_full().min_h_0().min_w_0().flex().flex_col().items_center().justify_center().gap_2();
        let mut caption = name(path);
        match self.load_picture(path, if enlarged { 1536 } else { 512 }, window, cx) {
            Some(Ok(image)) => {
                if image_attachment_mime(&caption) != Some("image/svg+xml") {
                    caption = format!("{caption} · {} × {}", image.width, image.height);
                }
                frame = frame.child(div().w_full().min_h_0().flex_1().overflow_hidden()
                    .child(gpui::img(image.pixels).size_full().object_fit(ObjectFit::Contain)));
            }
            Some(Err(())) => frame = frame.child("无法预览此图片"),
            None => {}
        }
        frame.child(div().w_full().flex_none().truncate().text_center().text_size(px(15.))
            .text_color(rgb(self.palette.colors().text)).child(caption))
    }
}
