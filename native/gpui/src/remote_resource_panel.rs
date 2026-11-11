//! Explicit-click remote previews. Root owns routing and rechecks the originating
//! HistoryPane receipt before open/dispatch/publication. No URL loader or file IO.
use std::{cell::Cell, rc::Rc, sync::Arc};
use gpui::{div, img, prelude::*, px, rgb, Context, EventEmitter, FocusHandle,
    Image, ImageFormat, RenderImage, Window};
use gpui_base::{Dialog, DialogBackdrop, DialogPopup};
use serde_json::{json, Value};
use crate::{agent_wire::{AgentMethod, Response}, history_projection::{ResourceReceipt, resource_url},
    theme::{self, NativePalette, CARD_RADIUS}};

#[derive(Clone, Debug)]
pub struct RemotePreviewRequest { pub ticket: u64, pub method: AgentMethod, pub receipt: ResourceReceipt, pub params: Value }
#[derive(Clone)]
struct Pending { ticket: u64, receipt: ResourceReceipt, url: String, generation: u64 }
fn publishable(pending: &Pending, view: Option<&Pending>, current: bool) -> bool {
    current && view.is_some_and(|v| v.generation == pending.generation && v.receipt == pending.receipt && v.url == pending.url)
}
/// The panel retains the actual pending RPC after close/retirement. Only the
/// original terminal response or positive admission rejection frees its slot.
pub struct RemoteResourcePanel {
    tickets: Rc<Cell<u64>>, palette: NativePalette, focus: FocusHandle,
    generation: u64, view: Option<Pending>, pending: Option<Pending>,
    image: Option<Arc<RenderImage>>, error: Option<&'static str>,
}
impl EventEmitter<RemotePreviewRequest> for RemoteResourcePanel {}
impl RemoteResourcePanel {
    pub fn new(tickets: Rc<Cell<u64>>, cx: &mut Context<Self>) -> Self {
        Self { tickets, palette: NativePalette::default(), focus: cx.focus_handle(), generation: 0,
            view: None, pending: None, image: None, error: None }
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub fn busy(&self) -> bool { self.pending.is_some() }
    pub fn pending_receipt(&self) -> Option<&ResourceReceipt> { self.pending.as_ref().map(|p| &p.receipt) }
    pub fn visible_receipt(&self) -> Option<&ResourceReceipt> { self.view.as_ref().map(|p| &p.receipt) }
    pub fn owns_request(&self, request: &RemotePreviewRequest) -> bool {
        request.method == AgentMethod::RemotePreview && self.pending.as_ref().is_some_and(|p|
            p.ticket == request.ticket && p.receipt == request.receipt
            && request.params == json!({"target":p.receipt.target,"url":p.url})
            && publishable(p, self.view.as_ref(), true))
    }
    pub fn owns_response(&self, response: &Response) -> bool {
        self.pending.as_ref().is_some_and(|p| p.ticket == response.ticket
            && p.receipt.connection_epoch == response.connection_epoch && response.method == AgentMethod::RemotePreview)
    }
    /// Call only after HistoryPane::owns_resource on the currently selected pane.
    pub fn open(&mut self, receipt: ResourceReceipt, url: String, cx: &mut Context<Self>) -> bool {
        if self.pending.is_some() || !resource_url(&url) { return false; }
        let Some(generation) = self.generation.checked_add(1) else { return false; };
        let Some(ticket) = self.tickets.get().checked_add(1).filter(|n| *n <= 9_007_199_254_740_991) else { return false; };
        self.generation = generation; self.tickets.set(ticket);
        let pending = Pending { ticket, receipt: receipt.clone(), url: url.clone(), generation };
        self.view = Some(pending.clone()); self.pending = Some(pending); self.image = None; self.error = None;
        cx.emit(RemotePreviewRequest { ticket, method: AgentMethod::RemotePreview, receipt: receipt.clone(), params: json!({"target":receipt.target,"url":url}) });
        cx.notify(); true
    }
    /// Root calls on any selection/view/source invalidation and explicit close.
    /// No cancellation or claim of underlying network completion is implied.
    pub fn retire(&mut self, cx: &mut Context<Self>) {
        self.view = None; self.image = None; self.error = None; cx.notify();
    }
    /// Root computes `current` from the original pane's owns_resource NOW.
    pub fn receive(&mut self, response: &Response, current: bool, cx: &mut Context<Self>) {
        let Some(pending) = self.pending.as_ref().filter(|p| p.ticket == response.ticket
            && p.receipt.connection_epoch == response.connection_epoch && response.method == AgentMethod::RemotePreview) else { return; };
        let pending = pending.clone(); self.pending = None;
        if !publishable(&pending, self.view.as_ref(), current) {
            self.retire(cx); return;
        }
        self.image = response.result.as_ref().ok().and_then(|v| preview_bytes(v, &pending))
            .and_then(|(bytes, width, height)| {
                let image = Image::from_bytes(ImageFormat::Png, bytes).to_image_data(cx.svg_renderer()).ok()?;
                let size = image.size(0);
                (image.frame_count() == 1 && size.width.0 == width as i32 && size.height.0 == height as i32
                    && image.as_bytes(0)?.len() == width as usize * height as usize * 4).then_some(image)
            });
        self.error = self.image.is_none().then_some("远程预览失败或回执无效 · 可关闭后显式重试");
        cx.notify();
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        if self.pending.as_ref().is_some_and(|p| p.ticket == ticket) {
            self.pending = None; self.error = Some("远程预览未获传输准入"); cx.notify();
        }
    }
    /// Actual transport/process closure only, after its pending operations have
    /// drained. A disconnected/hidden UI or timeout should call retire instead.
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        if self.pending.as_ref().is_some_and(|p| p.receipt.connection_epoch == epoch) { self.pending = None; }
        if self.view.as_ref().is_some_and(|p| p.receipt.connection_epoch == epoch) { self.retire(cx); }
        cx.notify();
    }
    /// Mount once outside history/Composer clips. Root must retire stale receipts
    /// before rendering; response rejection alone does not hide an already open image.
    pub fn render_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        if self.view.is_none() { return div().into_any_element(); }
        let c = self.palette.colors();
        let width = (f32::from(window.viewport_size().width) - 32.).clamp(1., 560.);
        let height = (f32::from(window.viewport_size().height) - 144.).clamp(1., 512.);
        let mut popup = DialogPopup::new().w(px(width)).max_h(window.viewport_size().height).p_3()
            .rounded(px(CARD_RADIUS)).border_1().border_color(rgb(c.border)).bg(rgb(c.panel))
            .text_color(rgb(c.text)).flex().flex_col().gap_2()
            .child(div().child("远程图片预览"))
            .child(div().text_size(px(11.)).child("显式请求 · 独立有界 PNG · 外部资源可能包含敏感像素"));
        popup = if let Some(image) = &self.image { popup.child(img(image.clone()).w_full().h(px(height))) }
            else { popup.child(div().child(self.error.unwrap_or("正在请求受控预览…"))) };
        popup = popup.child(theme::button("remote-preview-close", "关闭", self.palette)
            .on_click(cx.listener(|this, _, _, cx| this.retire(cx))));
        let entity = cx.entity();
        Dialog::new(cx).focus_handle(self.focus.clone()).on_ok(|_, _, _| false)
            .on_open_change(move |open, _, _, cx| { if !open { entity.update(cx, |this, cx| this.retire(cx)); } })
            .backdrop(DialogBackdrop::new().size_full().bg(gpui::black().opacity(0.65))).popup(popup).into_any_element()
    }
}
impl Render for RemoteResourcePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { self.render_overlay(window, cx) }
}
fn exact(v: &Value, keys: &[&str]) -> bool {
    v.as_object().is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}
fn base64(text: &str) -> Option<Vec<u8>> {
    if text.is_empty() || text.len() > 131072 || text.len() % 4 != 0 { return None; }
    fn digit(c: u8) -> Option<u32> { Some(match c { b'A'..=b'Z' => u32::from(c-b'A'),
        b'a'..=b'z' => u32::from(c-b'a'+26), b'0'..=b'9' => u32::from(c-b'0'+52), b'+' => 62, b'/' => 63, _ => return None }) }
    let mut out = Vec::with_capacity(text.len()/4*3);
    for (index, q) in text.as_bytes().chunks_exact(4).enumerate() {
        let last = index + 1 == text.len()/4;
        let a = digit(q[0])?; let b = digit(q[1])?; out.push(((a<<2)|(b>>4)) as u8);
        if q[2] == b'=' { if !last || q[3] != b'=' || b&15 != 0 { return None; } }
        else { let c = digit(q[2])?; out.push(((b<<4)|(c>>2)) as u8);
            if q[3] == b'=' { if !last || c&3 != 0 { return None; } }
            else { out.push(((c<<6)|digit(q[3])?) as u8); }
        }
    }
    (out.len() <= 96*1024).then_some(out)
}
fn preview_bytes(value: &Value, pending: &Pending) -> Option<(Vec<u8>, u32, u32)> {
    if !exact(value, &["target", "url", "thumbnail"]) || value["target"] != pending.receipt.target
        || value["url"].as_str()? != pending.url { return None; }
    let v = &value["thumbnail"];
    if !exact(v, &["mimeType", "width", "height", "data"]) || v["mimeType"] != "image/png" { return None; }
    let width = u32::try_from(v["width"].as_u64()?).ok()?; let height = u32::try_from(v["height"].as_u64()?).ok()?;
    if width == 0 || height == 0 || width > 512 || height > 512 { return None; }
    let bytes = base64(v["data"].as_str()?)?;
    if bytes.get(..8)? != b"\x89PNG\r\n\x1a\n" { return None; }
    let mut offset = 8usize; let mut idat = false; let mut ended = false;
    while offset < bytes.len() {
        let header = bytes.get(offset..offset.checked_add(8)?)?;
        let length = u32::from_be_bytes(header[..4].try_into().ok()?) as usize;
        let end = offset.checked_add(length)?.checked_add(12)?; let chunk = bytes.get(offset..end)?;
        let kind = &header[4..8];
        let mut crc = u32::MAX;
        for byte in &chunk[4..chunk.len()-4] { crc ^= u32::from(*byte); for _ in 0..8 { crc = (crc>>1) ^ (0xedb88320 & 0u32.wrapping_sub(crc&1)); } }
        if !crc != u32::from_be_bytes(chunk[chunk.len()-4..].try_into().ok()?) { return None; }
        if offset == 8 {
            if kind != b"IHDR" || length != 13 || u32::from_be_bytes(chunk[8..12].try_into().ok()?) != width
                || u32::from_be_bytes(chunk[12..16].try_into().ok()?) != height { return None; }
        } else if kind == b"IHDR" { return None; }
        if !matches!(kind, b"IHDR" | b"IDAT" | b"IEND") { return None; }
        if kind == b"IDAT" { idat = true; }
        if kind == b"IEND" { if length != 0 || end != bytes.len() { return None; } ended = true; }
        offset = end;
    }
    (idat && ended).then_some((bytes, width, height))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn pending() -> Pending {
        Pending { ticket: 1, generation: 1, url: "https://example.test/image.png".into(), receipt: ResourceReceipt {
            target: json!({"cwd":"/work","sessionPath":"/sdk/a","sessionId":"session","selectionRevision":1}),
            entry_id: "real-entry".into(), branch_leaf: Some("leaf".into()), source_revision: "source".into(),
            connection_epoch: 1, view_epoch: 1, selection: 1, row_key: 1, row_revision: 1,
        } }
    }
    #[test]
    fn retired_views_and_changed_source_incarnations_reject_late_publication() {
        let p = pending(); assert!(publishable(&p, Some(&p), true));
        assert!(!publishable(&p, None, true)); assert!(!publishable(&p, Some(&p), false));
        let mut changed = p.clone(); changed.receipt.view_epoch += 1;
        assert!(!publishable(&p, Some(&changed), true));
        let mut changed = p.clone(); changed.receipt.row_revision += 1;
        assert!(!publishable(&p, Some(&changed), true));
        let mut changed = p.clone(); changed.receipt.branch_leaf = Some("new-leaf".into());
        assert!(!publishable(&p, Some(&changed), true));
        let mut changed = p.clone(); changed.receipt.source_revision = "new-source".into();
        assert!(!publishable(&p, Some(&changed), true));
    }
    #[test]
    fn bounded_png_receipt_rejects_cross_target_url_dimensions_and_mutation() {
        let p = pending();
        let good = json!({"target":p.receipt.target,"url":p.url,"thumbnail":{"mimeType":"image/png","width":1,"height":1,
            "data":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR4nGNgAAIAAAUAAXpeqz8AAAAASUVORK5CYII="}});
        assert!(preview_bytes(&good, &p).is_some());
        let mut wrong = good.clone(); wrong["url"] = json!("https://example.test/other.png"); assert!(preview_bytes(&wrong, &p).is_none());
        let mut wrong = good.clone(); wrong["target"]["selectionRevision"] = json!(2); assert!(preview_bytes(&wrong, &p).is_none());
        let mut wrong = good.clone(); wrong["thumbnail"]["width"] = json!(513); assert!(preview_bytes(&wrong, &p).is_none());
        let mut wrong = good; wrong["thumbnail"]["data"] = json!("AAAA"); assert!(preview_bytes(&wrong, &p).is_none());
    }
    #[test]
    fn canonical_base64_and_remote_urls_only() {
        assert_eq!(base64("AA=="), Some(vec![0]));
        for bad in ["AB==", "AAB=", "AA", "AA==\n", "data:image/png;base64,AA=="] { assert!(base64(bad).is_none()); }
        for bad in ["file:///tmp/a", "https://u:p@host/a", "https://host\\path", "https://host/\n"] { assert!(!resource_url(bad)); }
    }
}
