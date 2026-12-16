//! Space opens a local quick look. Arrows keep the same selection model and
//! changing pages never resolves the host's file request.
use super::{browser::Browser, management::bytes, panel::name, pictures::{self, Picture}};
use crate::{controls::{SmoothScrollHandle, primary_activation}, glass_window::project_picker::popup_button, p4_models::panel_style as style};
use gpui::{Context, Div, ObjectFit, SharedString, Stateful, Window, div, prelude::*, px, rgb};
use oneiron_files::preview::{self, Kind};
use std::{path::PathBuf, sync::Arc};

pub(super) struct Quick {
    pub path: PathBuf, page: usize, size: u64, request: Arc<()>, scroll: SmoothScrollHandle,
    still: bool, kind: Option<Kind>, text: SharedString, picture: Option<Picture>, pub error: Option<String>,
}
impl Quick {
    pub(super) fn release(&mut self, window: &mut Window) {
        if let Some(image) = self.picture.take() { let _ = window.drop_image(image.pixels); }
    }
}

impl Browser {
    pub(super) fn quick_look(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.dir.rows.find(&path) { self.dir.cursor = Some(i); }
        if let Some(view) = &mut self.quick { view.release(window); }
        let still = self.image_path() == Some(path.as_path()) || self.dir.rows.find(&path).is_none() && pictures::image_file(&path);
        let size = self.dir.rows.find(&path).map_or(0, |i| self.dir.entry(i).bytes);
        self.quick = Some(Quick { path, page: 0, size, request: Arc::new(()), scroll: Default::default(), still,
            text: SharedString::default(), kind: None, picture: None, error: None });
        window.focus(&self.list, cx);
        if !still { self.quick_page(0, window, cx); }
        cx.notify();
    }

    fn quick_page(&mut self, page: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(quick) = self.quick.as_mut() else { return };
        let path = quick.path.clone();
        let request = Arc::new(());
        quick.request = request.clone();
        let hidden = self.dir.hidden;
        self.background(window, cx, move || {
            let doc = preview::inspect(&path, page, hidden)?;
            let picture = doc.image.map(|bytes| pictures::decode_bytes(&bytes, 1536).ok_or_else(|| "此页暂无画面".to_owned())).transpose()?;
            Ok::<_, String>((doc.kind, doc.text, picture))
        }, move |this, result, window, _| {
            let Some(view) = this.quick.as_mut().filter(|q| Arc::ptr_eq(&q.request, &request)) else { return };
            match result {
                Ok((kind, text, picture)) => {
                    view.release(window);
                    view.page = page;
                    view.text = text.into();
                    view.kind = Some(kind);
                    view.picture = picture;
                    view.error = None;
                    view.scroll.native().set_offset(Default::default());
                }
                Err(error) => view.error = Some(error),
            }
        });
    }

    pub(super) fn quick_key(&mut self, key: &str, held: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "escape" | "space" => {
                if !held && let Some(mut view) = self.quick.take() {
                    view.release(window);
                    window.focus(&self.list, cx);
                    self.reveal(window);
                }
            }
            "left" | "right" | "up" | "down" if self.dir.len() > 0 => {
                let current = self.dir.cursor.unwrap_or(0);
                let row = if matches!(key, "left" | "up") { current.saturating_sub(1) } else { (current + 1).min(self.dir.len()-1) };
                if row != current {
                    if self.dir.count() <= 1 { self.dir.pick(row, false, false); }
                    self.quick_look(self.dir.entry(row).path.clone(), window, cx);
                }
            }
            "pageup" | "pagedown" => {
                let Some(view) = &self.quick else { return false };
                let mut page = if key == "pageup" { view.page.saturating_sub(1) } else { view.page + 1 };
                match view.kind {
                    Some(Kind::Model) => page = if key == "pageup" { (view.page + 11) % 12 } else { page % 12 },
                    Some(Kind::Text | Kind::Markdown) if page as u64 * preview::TEXT_PAGE < view.size => (),
                    Some(Kind::Audio | Kind::Video | Kind::Pdf) => (),
                    _ => return false,
                }
                if page != view.page { self.quick_page(page, window, cx); }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(super) fn quick_view(&self, quick: &Quick, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let mut bar = div().flex().flex_wrap().w_full().items_center().flex_none().gap_1().child(div().flex_1().min_w_0().truncate()
            .child(format!("{} · {}", name(&quick.path), bytes(quick.size))));
        let paging = match quick.kind {
            Some(Kind::Video | Kind::Audio) => Some(("−5 秒", "+5 秒")),
            Some(Kind::Pdf) => Some(("上页", "下页")),
            Some(Kind::Model) => Some(("左转", "右转")),
            Some(Kind::Text | Kind::Markdown) if quick.size > preview::TEXT_PAGE => Some(("上页", "下页")),
            _ => None,
        };
        if matches!(quick.kind, Some(Kind::Video | Kind::Audio)) {
            bar = bar.child(popup_button("quick-player", "系统播放", true, p, window, cx).flex_none()
                .on_click(cx.listener(|this, e, window, cx| {
                    if primary_activation(e) { this.command(super::management::Cmd::Open, window, cx); }
                })));
        }
        let mut actions = vec![("‹", "left"), ("›", "right")];
        if let Some((prev, next)) = paging { actions.extend([(prev, "pageup"), (next, "pagedown")]); }
        actions.push(("返回", "escape"));
        for (i,(title,key)) in actions.into_iter().enumerate() {
            bar = bar.child(popup_button(("quick-action", i), title, true, p, window, cx).flex_none().px_2()
                .on_click(cx.listener(move |this, e, window, cx| { if primary_activation(e) { this.quick_key(key, false, window, cx); } })));
        }
        let mut root = div().id("file-quick").size_full().flex().flex_col().p_3().gap_2().track_focus(&self.list)
            .capture_key_down(cx.listener(Self::key)).child(bar);
        if quick.still { root = root.child(self.picture(&quick.path, true, window, cx)); }
        else if let Some(picture) = &quick.picture {
            root = root.child(div().min_h_0().flex_1().overflow_hidden().child(gpui::img(picture.pixels.clone()).size_full().object_fit(ObjectFit::Contain)))
                .child(div().text_center().text_color(rgb(p.colors().muted)).child(quick.text.clone()));
        } else {
            let body = if quick.kind == Some(Kind::Markdown) {
                gpui_base::TextView::markdown("file-markdown", quick.text.clone()).scrollable(false)
                    .image_source(|_| gpui::ImageSource::Custom(Arc::new(|_,_| None))).on_link_click(|_,_,_,_| {}).into_any_element()
            } else {
                div().w_full().whitespace_normal().text_size(px(16.)).line_height(px(23.)).child(quick.text.clone()).into_any_element()
            };
            root = root.child(style::scroll_viewport("file-quick-body", &quick.scroll, p, cx).flex_1().min_h_0().child(body));
        }
        root.when_some(quick.error.clone(), |d, error| d.child(div().text_color(rgb(p.selection_ink())).child(error)))
    }
}
