//! Session-owned, explicit Node thumbnail preview. No resource/path/URL loader.
//! Keep one Entity alive alongside AttachmentPanel. Mount it ONCE at the workspace
//! Root (outside composer/history scroll clips); Render uses the SDK Dialog's
//! anchored/deferred overlay and focus trap. Never replace the parent Entity.
//! Parent registers AgentMethod::AttachmentsPreview ("attachments.preview"),
//! subscribes to PreviewRequest and routes Response/rejected/owner_closed here.
//! Attachment removal/replacement retires the view via close; this component
//! neither mutates original attachment IDs nor owns original image bytes.
use std::{cell::Cell, collections::BTreeSet, rc::Rc, sync::Arc};
use gpui::{div, img, prelude::*, px, rgb, AnyElement, Context, EventEmitter,
    FocusHandle, Image, ImageFormat, MouseButton, RenderImage, Window};
use gpui_base::{Dialog, DialogBackdrop, DialogPopup};
use serde_json::{json, Value};
use crate::{agent_wire::{AgentMethod, Response}, conversation_state::ConversationTarget,
    theme::{self, NativePalette, CARD_RADIUS}};

const MAX_BYTES: usize = 96 * 1024;
const MAX_SIDE: u32 = 512;
const MAX_SAFE: u64 = 9_007_199_254_740_991;
#[derive(Clone, Debug)]
pub struct PreviewRequest { pub ticket: u64, pub method: AgentMethod, pub params: Value }
/// Emitted only for the successfully decoded, current private draft thumbnail.
/// Parent must revalidate its original draft/attachment/cursor receipt.
#[derive(Clone, Debug)]
pub struct PreviewReference { pub id: String, pub generation: u64 }
#[derive(Clone, Debug, PartialEq, Eq)]
struct Scope { target: ConversationTarget, epoch: u64, selection: u64 }
#[derive(Clone, Debug, PartialEq, Eq)]
struct Intent { scope: Scope, generation: u64, id: String }
#[derive(Clone, Debug)]
struct Pending { ticket: u64, intent: Intent }
#[derive(Default)]
struct Model {
    scope: Option<Scope>, active: bool, generation: u64, view: Option<Intent>,
    pending: Option<Pending>, closed: BTreeSet<u64>,
}
impl Model {
    fn retire(&mut self) { self.view = None; self.generation = self.generation.saturating_add(1); }
    fn set_scope(&mut self, target: ConversationTarget, epoch: u64, selection: u64, active: bool) {
        let scope = (target.valid() && epoch > 0 && epoch <= MAX_SAFE && selection > 0 && selection <= MAX_SAFE)
            .then_some(Scope { target, epoch, selection });
        let active = active && scope.as_ref().is_some_and(|s| !self.closed.contains(&s.epoch));
        if self.scope != scope || self.active != active { self.retire(); }
        self.scope = scope; self.active = active;
    }
    fn open(&mut self, id: &str, ticket: u64) -> Option<Intent> {
        let scope = self.scope.clone()?;
        if !self.active || self.closed.contains(&scope.epoch) || self.pending.is_some()
            || self.view.is_some() || !valid_id(id) || ticket == 0 || ticket > MAX_SAFE
            || self.generation >= u64::MAX - 1 { return None; }
        self.generation += 1;
        let intent = Intent { scope, generation: self.generation, id: id.into() };
        self.pending = Some(Pending { ticket, intent: intent.clone() });
        self.view = Some(intent.clone()); Some(intent)
    }
    fn current(&self, intent: &Intent) -> bool {
        self.active && self.view.as_ref() == Some(intent) && self.scope.as_ref() == Some(&intent.scope)
            && !self.closed.contains(&intent.scope.epoch)
    }
    fn can_reference(&self, intent: &Intent, decoded: bool) -> bool {
        decoded && self.pending.is_none() && self.current(intent)
    }
    // Removes only the actual matching RPC. Retired views drain without parsing
    // or decoding data, and never recreate a view or move keyboard focus.
    fn receive(&mut self, response: &Response) -> Option<(Intent, bool)> {
        let pending = self.pending.as_ref()?;
        if pending.ticket != response.ticket || pending.intent.scope.epoch != response.connection_epoch
            || response.method != AgentMethod::AttachmentsPreview { return None; }
        let intent = self.pending.take()?.intent;
        let current = self.current(&intent); Some((intent, current))
    }
    fn owner_closed(&mut self, epoch: u64) {
        self.closed.insert(epoch);
        if self.pending.as_ref().is_some_and(|p| p.intent.scope.epoch == epoch) { self.pending = None; }
        if self.scope.as_ref().is_some_and(|s| s.epoch == epoch) { self.active = false; self.retire(); }
    }
}
fn valid_id(id: &str) -> bool {
    let Some(id) = id.strip_prefix("attachment-") else { return false; };
    let b = id.as_bytes();
    b.len() == 36 && b.iter().enumerate().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { *c == b'-' }
        else { c.is_ascii_digit() || (b'a'..=b'f').contains(c) })
        && b[14] == b'4' && matches!(b[19], b'8' | b'9' | b'a' | b'b')
}
fn exact(value: &Value, keys: &[&str]) -> bool {
    value.as_object().is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}
/// Canonical RFC4648 standard alphabet, required padding, no whitespace, URL
/// alphabet, data URI or nonzero unused bits. Allocate only after encoded bound.
fn base64(data: &str) -> Option<Vec<u8>> {
    if data.is_empty() || data.len() > MAX_BYTES.div_ceil(3) * 4 || data.len() % 4 != 0 { return None; }
    fn sextet(b: u8) -> Option<u32> { Some(match b {
        b'A'..=b'Z' => (b - b'A') as u32, b'a'..=b'z' => (b - b'a' + 26) as u32,
        b'0'..=b'9' => (b - b'0' + 52) as u32, b'+' => 62, b'/' => 63, _ => return None,
    }) }
    let mut out = Vec::with_capacity(data.len() / 4 * 3);
    for (i, q) in data.as_bytes().chunks_exact(4).enumerate() {
        let last = i + 1 == data.len() / 4;
        let a = sextet(q[0])?; let b = sextet(q[1])?;
        out.push(((a << 2) | (b >> 4)) as u8);
        if q[2] == b'=' {
            if !last || q[3] != b'=' || b & 15 != 0 { return None; }
        } else {
            let c = sextet(q[2])?; out.push(((b << 4) | (c >> 2)) as u8);
            if q[3] == b'=' { if !last || c & 3 != 0 { return None; } }
            else { out.push(((c << 6) | sextet(q[3])?) as u8); }
        }
    }
    (out.len() <= MAX_BYTES).then_some(out)
}
// PNG's IEEE CRC-32 covers the chunk type and data, including empty IEND.
// Keep this container check independent of the framework's decoder policy.
fn png_crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 { crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1)); }
    }
    !crc
}
struct Thumbnail { bytes: Vec<u8>, width: u32, height: u32 }
impl Thumbnail {
    fn parse(value: &Value, intent: &Intent) -> Option<Self> {
        if !exact(value, &["target", "id", "thumbnail"]) || value["target"] != intent.scope.target.wire(intent.scope.selection)
            || value["id"].as_str()? != intent.id { return None; }
        let v = &value["thumbnail"];
        if !exact(v, &["mimeType", "width", "height", "data"]) || v["mimeType"] != "image/png" { return None; }
        let width = u32::try_from(v["width"].as_u64()?).ok()?;
        let height = u32::try_from(v["height"].as_u64()?).ok()?;
        if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE { return None; }
        let bytes = base64(v["data"].as_str()?)?;
        // Bound the real PNG dimensions BEFORE the framework decoder allocates.
        // Require a single static PNG container, exact IHDR/IEND, no trailing
        // data or metadata. Validate every chunk CRC here; inflate/pixels follow
        // in GPUI only after this independently bounded container check.
        if bytes.get(..8)? != b"\x89PNG\r\n\x1a\n" { return None; }
        let mut offset = 8usize; let mut first = true; let mut idat = false; let mut ended = false;
        while offset < bytes.len() {
            let header = bytes.get(offset..offset.checked_add(8)?)?;
            let len = u32::from_be_bytes(header[..4].try_into().ok()?) as usize;
            let end = offset.checked_add(12)?.checked_add(len)?;
            let chunk = bytes.get(offset..end)?; let kind = &header[4..8];
            let crc_offset = chunk.len().checked_sub(4)?;
            if png_crc32(&chunk[4..crc_offset]) != u32::from_be_bytes(chunk[crc_offset..].try_into().ok()?) {
                return None;
            }
            if first {
                if kind != b"IHDR" || len != 13 || u32::from_be_bytes(chunk[8..12].try_into().ok()?) != width
                    || u32::from_be_bytes(chunk[12..16].try_into().ok()?) != height { return None; }
            } else if kind == b"IHDR" { return None; }
            // Derived thumbnails contain only raster chunks. Reject all
            // metadata, palette and animation chunks before the decoder.
            if !matches!(kind, b"IHDR" | b"IDAT" | b"IEND") { return None; }
            if kind == b"IDAT" { idat = true; }
            if kind == b"IEND" { if len != 0 || end != bytes.len() { return None; } ended = true; }
            first = false; offset = end;
        }
        (idat && ended).then_some(Self { bytes, width, height })
    }
}

pub struct ImagePreview {
    model: Model, tickets: Rc<Cell<u64>>, palette: NativePalette, focus: FocusHandle,
    return_focus: Option<FocusHandle>, image: Option<Arc<RenderImage>>, error: Option<&'static str>,
}
impl EventEmitter<PreviewRequest> for ImagePreview {}
impl EventEmitter<PreviewReference> for ImagePreview {}
impl ImagePreview {
    pub fn new(tickets: Rc<Cell<u64>>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { model: Model::default(), tickets, palette: NativePalette::default(), focus: cx.focus_handle(),
            return_focus: None, image: None, error: None }
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub fn set_scope(&mut self, target: ConversationTarget, epoch: u64, selection: u64, active: bool, cx: &mut Context<Self>) {
        let generation = self.model.generation;
        self.model.set_scope(target, epoch, selection, active);
        if generation != self.model.generation { self.image = None; self.error = None; self.return_focus = None; }
        cx.notify();
    }
    /// Caller verifies id remains in its original attachment list and no other
    /// modal is active. Only explicit activation requests a Node thumbnail.
    pub fn open(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(ticket) = self.tickets.get().checked_add(1).filter(|t| *t <= MAX_SAFE) else { return false; };
        let Some(intent) = self.model.open(id, ticket) else { return false; };
        self.tickets.set(ticket); self.image = None; self.error = None;
        self.return_focus = window.focused(cx);
        cx.emit(PreviewRequest { ticket, method: AgentMethod::AttachmentsPreview,
            params: json!({"target": intent.scope.target.wire(intent.scope.selection), "id": id}) });
        let weak = cx.entity().downgrade();
        window.defer(cx, move |window, cx| { if let Some(entity) = weak.upgrade() {
            let focus = {
                let this = entity.read(cx);
                this.model.current(&intent).then(|| this.focus.clone())
            };
            if let Some(focus) = focus { focus.focus(window, cx); }
        }});
        cx.notify(); true
    }
    pub fn reference_generation(&self) -> Option<u64> { self.model.view.as_ref().filter(|i| self.model.current(i)).map(|i| i.generation) }
    pub fn is_open(&self) -> bool { self.model.view.is_some() }
    pub fn busy(&self) -> bool { self.model.pending.is_some() }
    /// Closing retires display only. The actual RPC stays pending until its
    /// Response or owner Closed receipt, including on selection changes.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let restore = self.model.view.is_some() && self.focus.contains_focused(window, cx);
        self.model.retire(); self.image = None; self.error = None;
        if let Some(focus) = self.return_focus.take().filter(|_| restore) { focus.focus(window, cx); }
        cx.notify();
    }
    pub fn receive(&mut self, response: &Response, cx: &mut Context<Self>) {
        let Some((intent, current)) = self.model.receive(response) else { return; };
        if current {
            self.image = response.result.as_ref().ok().and_then(|v| Thumbnail::parse(v, &intent)).and_then(|thumbnail| {
                // This API directly decodes owned PNG bytes; it never enters
                // ImageSource::Resource, network, filesystem or an asset loader.
                let image = Image::from_bytes(ImageFormat::Png, thumbnail.bytes).to_image_data(cx.svg_renderer()).ok()?;
                let size = image.size(0);
                (image.frame_count() == 1 && size.width.0 == thumbnail.width as i32 && size.height.0 == thumbnail.height as i32
                    && image.as_bytes(0)?.len() == thumbnail.width as usize * thumbnail.height as usize * 4).then_some(image)
            });
            self.error = self.image.is_none().then_some("缩略图回执无效或预览失败；原附件保留。");
        }
        cx.notify();
    }
    /// Positive transport admission rejection only; timeout leaves RPC pending.
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        let Some(p) = self.model.pending.as_ref().filter(|p| p.ticket == ticket) else { return; };
        self.receive(&Response { connection_epoch: p.intent.scope.epoch, ticket, id: 0,
            method: AgentMethod::AttachmentsPreview, result: Err("transport admission rejected".into()) }, cx);
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.model.owner_closed(epoch);
        if self.model.view.is_none() { self.image = None; self.error = None; self.return_focus = None; }
        cx.notify();
    }
    /// Optional Root hook. Invoke outside all input/history scroll clips; use
    /// either this hook OR the Entity's Render implementation, never both.
    pub fn render_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(intent) = self.model.view.clone().filter(|i| self.model.current(i)) else { return div().into_any_element(); };
        let c = self.palette.colors(); let generation = intent.generation;
        let width = (f32::from(window.viewport_size().width) - 32.).clamp(1., 560.);
        let image_height = (f32::from(window.viewport_size().height) - 144.).clamp(1., 512.);
        let mut content = DialogPopup::new().w(px(width)).max_h(window.viewport_size().height).p_3()
            .rounded(px(CARD_RADIUS)).border_1().border_color(rgb(c.border)).bg(rgb(c.panel))
            .text_color(rgb(c.text)).flex().flex_col().gap_2()
            .child(div().text_size(px(14.)).child("图像预览"))
            .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child("受控缩略图 · 双击插入图像编号；发送仍由用户触发"));
        content = if let Some(image) = &self.image {
            let reference = intent.clone();
            content.child(div().id("draft-image-reference").w_full()
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    if event.click_count != 2 || !this.model.can_reference(&reference, this.image.is_some()) { return; }
                    // Retire before emitting, so a repeated queued mouse event
                    // cannot consume this view twice. No submit/queue operation.
                    let event = PreviewReference { id: reference.id.clone(), generation: reference.generation };
                    this.close(window, cx); cx.emit(event);
                }))
                .child(img(image.clone()).w_full().h(px(image_height))))
        } else { content.child(div().text_size(px(12.)).child(self.error.unwrap_or("正在读取缩略图…"))) };
        content = content.child(theme::button("image-preview-close", "关闭", self.palette)
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.model.view.as_ref().is_some_and(|i| i.generation == generation) { this.close(window, cx); }
            })));
        let entity = cx.entity();
        Dialog::new(cx).focus_handle(self.focus.clone()).on_ok(|_, _, _| false)
            .on_open_change(move |open, _, window, cx| {
                if !open { entity.update(cx, |this, cx| {
                    if this.model.view.as_ref().is_some_and(|i| i.generation == generation) { this.close(window, cx); }
                }); }
            })
            .backdrop(DialogBackdrop::new().size_full().bg(gpui::black().opacity(0.65)))
            .popup(content).into_any_element()
    }
}
impl Render for ImagePreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { self.render_overlay(window, cx) }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "attachment-12345678-1234-4234-8234-123456789abc";
    fn model() -> Model {
        let mut m = Model::default(); m.set_scope(ConversationTarget::new_session("/project".into()), 1, 1, true); m
    }
    fn response(intent: &Intent, ticket: u64) -> Response {
        Response { connection_epoch: intent.scope.epoch, ticket, id: 99,
            method: AgentMethod::AttachmentsPreview, result: Ok(json!({"target": intent.scope.target.wire(intent.scope.selection),
                "id": ID, "thumbnail": {"mimeType":"image/png","width":1,"height":1,
                "data":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR4nGNgAAIAAAUAAXpeqz8AAAAASUVORK5CYII="}})) }
    }
    #[test]
    fn closed_or_aba_receipts_drain_without_reopening() {
        let mut m = model(); let i = m.open(ID, 1).unwrap(); m.retire();
        assert!(m.pending.is_some()); assert_eq!(m.receive(&response(&i, 1)), Some((i, false))); assert!(m.view.is_none());
        let i = m.open(ID, 2).unwrap();
        m.set_scope(ConversationTarget::new_session("/other".into()), 1, 1, true);
        m.set_scope(ConversationTarget::new_session("/project".into()), 1, 1, true);
        assert_eq!(m.receive(&response(&i, 2)), Some((i, false))); assert!(m.view.is_none());
        let i = m.open(ID, 3).unwrap();
        m.set_scope(i.scope.target.clone(), 1, 1, false);
        assert!(m.pending.is_some());
        m.set_scope(i.scope.target.clone(), 1, 1, true);
        assert_eq!(m.receive(&response(&i, 3)), Some((i, false)));
        assert!(m.pending.is_none()); assert!(m.view.is_none());
    }
    #[test]
    fn reference_requires_decoded_current_receipt_and_is_single_consumer() {
        let mut m = model(); let i = m.open(ID, 1).unwrap();
        assert!(!m.can_reference(&i, true)); // Actual preview RPC still pending.
        assert_eq!(m.receive(&response(&i, 1)), Some((i.clone(), true)));
        assert!(!m.can_reference(&i, false));
        assert!(m.can_reference(&i, true));
        m.retire(); assert!(!m.can_reference(&i, true));
        let next = m.open(ID, 2).unwrap();
        m.receive(&response(&next, 2));
        assert!(!m.can_reference(&i, true)); assert!(m.can_reference(&next, true));
        m.set_scope(next.scope.target.clone(), 1, 2, true);
        assert!(!m.can_reference(&next, true));
    }
    #[test]
    fn exact_rpc_and_owner_fences() {
        let mut m = model(); let i = m.open(ID, 1).unwrap(); let mut r = response(&i, 2);
        assert!(m.receive(&r).is_none()); r.ticket = 1; r.connection_epoch = 2;
        assert!(m.receive(&r).is_none()); assert!(m.pending.is_some());
        m.owner_closed(2); assert!(m.current(&i)); m.owner_closed(1);
        assert!(m.pending.is_none()); assert!(m.view.is_none());
        m.set_scope(i.scope.target, 1, 2, true); assert!(m.open(ID, 3).is_none());
    }
    #[test]
    fn canonical_base64_and_budget() {
        assert_eq!(base64("TQ=="), Some(vec![77])); assert_eq!(base64("TWE="), Some(vec![77, 97]));
        for bad in ["", "TQ", "TQ==\n", "TR==", "TWF=", "AA-A", "AA_A", "AA==AAAA", "data:image/png;base64,TQ=="] {
            assert!(base64(bad).is_none(), "{bad}");
        }
        assert!(base64(&"A".repeat((MAX_BYTES / 3 + 1) * 4)).is_none());
    }
    fn encoded(bytes: &[u8]) -> String {
        const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for q in bytes.chunks(3) {
            let a = q[0]; let b = q.get(1).copied().unwrap_or(0); let c = q.get(2).copied().unwrap_or(0);
            out.push(ALPHABET[(a >> 2) as usize] as char);
            out.push(ALPHABET[(((a & 3) << 4) | (b >> 4)) as usize] as char);
            out.push(if q.len() > 1 { ALPHABET[(((b & 15) << 2) | (c >> 6)) as usize] as char } else { '=' });
            out.push(if q.len() > 2 { ALPHABET[(c & 63) as usize] as char } else { '=' });
        }
        out
    }
    #[test]
    fn corrupted_iend_crc_is_rejected_before_decode() {
        let mut m = model(); let i = m.open(ID, 1).unwrap(); let mut v = response(&i, 1).result.unwrap();
        let mut bytes = base64(v["thumbnail"]["data"].as_str().unwrap()).unwrap();
        assert_eq!(&bytes[bytes.len() - 8..bytes.len() - 4], b"IEND");
        assert!(Thumbnail::parse(&v, &i).is_some());
        *bytes.last_mut().unwrap() ^= 1;
        v["thumbnail"]["data"] = json!(encoded(&bytes));
        assert!(Thumbnail::parse(&v, &i).is_none());
    }
    #[test]
    fn every_chunk_crc_and_metadata_are_checked_independently() {
        assert_eq!(png_crc32(b"123456789"), 0xcbf4_3926);
        let mut m = model(); let i = m.open(ID, 1).unwrap(); let v = response(&i, 1).result.unwrap();
        assert!(Thumbnail::parse(&v, &i).is_some());
        let bytes = base64(v["thumbnail"]["data"].as_str().unwrap()).unwrap();
        // The former 1x1 fixture had a valid raster but an invalid IDAT CRC.
        // Keep it rejected independently of the decoder's CRC policy.
        let mut invalid_fixture = v.clone();
        invalid_fixture["thumbnail"]["data"] = json!("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR4nGNgAAIAAAUAAen63NgAAAAASUVORK5CYII=");
        assert!(Thumbnail::parse(&invalid_fixture, &i).is_none());
        let mut offset = 8;
        while offset < bytes.len() {
            let len = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
            let end = offset + 12 + len;
            let mut corrupt = bytes.clone(); corrupt[end - 1] ^= 1;
            let mut changed = v.clone(); changed["thumbnail"]["data"] = json!(encoded(&corrupt));
            assert!(Thumbnail::parse(&changed, &i).is_none(), "chunk at {offset}");
            offset = end;
        }
        // A well-formed, CRC-valid ancillary chunk is still outside the derived format.
        let mut gamma = vec![0, 0, 0, 4]; gamma.extend_from_slice(b"gAMA");
        gamma.extend_from_slice(&45_455u32.to_be_bytes());
        gamma.extend_from_slice(&png_crc32(&gamma[4..]).to_be_bytes());
        let mut metadata = bytes.clone(); metadata.splice(33..33, gamma);
        let mut changed = v; changed["thumbnail"]["data"] = json!(encoded(&metadata));
        assert!(Thumbnail::parse(&changed, &i).is_none());
    }
    #[test]
    fn bounded_static_png_receipt_only() {
        let mut m = model(); let i = m.open(ID, 1).unwrap(); let r = response(&i, 1);
        let mut v = r.result.unwrap(); assert!(Thumbnail::parse(&v, &i).is_some());
        v["thumbnail"]["width"] = json!(513); assert!(Thumbnail::parse(&v, &i).is_none());
        v["thumbnail"]["width"] = json!(2); assert!(Thumbnail::parse(&v, &i).is_none());
        v["thumbnail"]["width"] = json!(1); v["thumbnail"]["path"] = json!("/tmp/original.png");
        assert!(Thumbnail::parse(&v, &i).is_none()); v["thumbnail"].as_object_mut().unwrap().remove("path");
        v["id"] = json!("attachment-12345678-1234-4234-8234-123456789abd"); assert!(Thumbnail::parse(&v, &i).is_none());
        v["id"] = json!(ID); v["thumbnail"]["data"] = json!("https://example.invalid/image.png");
        assert!(Thumbnail::parse(&v, &i).is_none());
    }
}
