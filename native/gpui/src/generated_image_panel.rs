//! Private-source generated images: opaque metadata first, derived PNG only on
//! click. No tool-text discovery, original-path reads, URL loader or model call.
use std::{cell::Cell, collections::{BTreeMap, BTreeSet}, rc::Rc, sync::Arc};
use gpui::{div, img, prelude::*, px, rgb, Context, EventEmitter, Image, ImageFormat, RenderImage, Window};
use serde_json::{json, Value};
use crate::{agent_wire::{generated_image_id, AgentMethod, Response}, conversation_state::ConversationTarget,
    theme::{self, NativePalette}};
const SAFE: u64 = 9_007_199_254_740_991;
#[derive(Clone, Debug)]
pub struct GeneratedRequest { pub ticket: u64, pub method: AgentMethod, pub params: Value }
#[derive(Clone, Debug)]
pub struct GeneratedReference { pub ticket: u64, pub id: String, pub path: String }
#[derive(Clone, Debug, PartialEq, Eq)]
struct Scope { target: ConversationTarget, epoch: u64, selection: u64 }
#[derive(Clone)]
struct Pending { method: AgentMethod, scope: Scope, generation: u64, id: Option<String> }
#[derive(Clone, Debug, PartialEq, Eq)]
struct Metadata { id: String, width: u64, height: u64, bytes: u64, model: String }
fn exact(v: &Value, keys: &[&str]) -> bool {
    v.as_object().is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}
fn metadata(v: &Value) -> Option<Metadata> {
    if !exact(v, &["id", "width", "height", "byteLength", "requestedModel", "resolvedModel"])
        || !v["resolvedModel"].is_null() { return None; }
    let id = v["id"].as_str()?;
    let width = v["width"].as_u64()?; let height = v["height"].as_u64()?; let bytes = v["byteLength"].as_u64()?;
    let model = v["requestedModel"].as_str()?;
    if !generated_image_id(id) || !(1..=4096).contains(&width) || !(1..=4096).contains(&height)
        || width * height > 16_000_000 || !(1..=16 * 1024 * 1024).contains(&bytes)
        || !matches!(model, "gpt-image-2" | "gpt-image-2.5-flare" | "gpt-image-2.5-sunburst") { return None; }
    Some(Metadata { id: id.into(), width, height, bytes, model: model.into() })
}
fn list(v: &Value, target: &Value) -> Option<Vec<Metadata>> {
    if !exact(v, &["target", "images"]) || &v["target"] != target { return None; }
    let values = v["images"].as_array()?;
    if values.len() > 8 { return None; }
    let result = values.iter().map(metadata).collect::<Option<Vec<_>>>()?;
    let mut ids = std::collections::BTreeSet::new();
    if result.iter().any(|m| !ids.insert(&m.id)) || result.iter().map(|m| m.bytes).sum::<u64>() > 32 * 1024 * 1024 { return None; }
    Some(result)
}
fn reference_path(v: &Value) -> Option<String> {
    let p = v.as_str()?;
    if p.is_empty() || p.encode_utf16().count() > 512 || p.starts_with('/') || p.contains('\\')
        || p.contains(':') || p.chars().any(char::is_control) || !p.to_ascii_lowercase().ends_with(".png")
        || p.split('/').any(|s| s.is_empty() || matches!(s, "." | "..")) { return None; }
    Some(p.into())
}
// Same bounded thumbnail wire format as ImagePreview. Container/CRC checks
// precede GPUI's actual raster decode, with no Resource/ImageSource URL path.
fn png_thumbnail(v: &Value) -> Option<(Vec<u8>, u32, u32)> {
    if !exact(v, &["mimeType", "width", "height", "data"]) || v["mimeType"] != "image/png" { return None; }
    let w = u32::try_from(v["width"].as_u64()?).ok()?;
    let h = u32::try_from(v["height"].as_u64()?).ok()?;
    if !(1..=512).contains(&w) || !(1..=512).contains(&h) { return None; }
    let data = v["data"].as_str()?;
    if data.is_empty() || data.len() > 128 * 1024 || data.len() % 4 != 0 { return None; }
    fn sextet(b: u8) -> Option<u32> { Some(match b {
        b'A'..=b'Z' => (b-b'A') as u32, b'a'..=b'z' => (b-b'a'+26) as u32,
        b'0'..=b'9' => (b-b'0'+52) as u32, b'+' => 62, b'/' => 63, _ => return None,
    }) }
    let mut bytes = Vec::with_capacity(data.len()/4*3);
    for (i, q) in data.as_bytes().chunks_exact(4).enumerate() {
        let last = i + 1 == data.len()/4; let a = sextet(q[0])?; let b = sextet(q[1])?;
        bytes.push(((a<<2)|(b>>4)) as u8);
        if q[2] == b'=' { if !last || q[3] != b'=' || b & 15 != 0 { return None; } }
        else { let c = sextet(q[2])?; bytes.push(((b<<4)|(c>>2)) as u8);
            if q[3] == b'=' { if !last || c & 3 != 0 { return None; } }
            else { bytes.push(((c<<6)|sextet(q[3])?) as u8); }
        }
    }
    if bytes.len() > 96*1024 || bytes.get(..8)? != b"\x89PNG\r\n\x1a\n" { return None; }
    let mut offset = 8usize; let mut first = true; let mut idat = false; let mut ended = false;
    while offset < bytes.len() {
        let header = bytes.get(offset..offset.checked_add(8)?)?;
        let len = u32::from_be_bytes(header[..4].try_into().ok()?) as usize;
        let end = offset.checked_add(12)?.checked_add(len)?; let chunk = bytes.get(offset..end)?;
        let kind = &header[4..8]; let crc_offset = chunk.len().checked_sub(4)?;
        let mut crc = u32::MAX;
        for b in &chunk[4..crc_offset] { crc ^= u32::from(*b);
            for _ in 0..8 { crc = (crc>>1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc&1)); }
        }
        if !crc != u32::from_be_bytes(chunk[crc_offset..].try_into().ok()?) { return None; }
        if first {
            if kind != b"IHDR" || len != 13 || u32::from_be_bytes(chunk[8..12].try_into().ok()?) != w
                || u32::from_be_bytes(chunk[12..16].try_into().ok()?) != h { return None; }
        } else if kind == b"IHDR" { return None; }
        if !matches!(kind, b"IHDR" | b"IDAT" | b"IEND") { return None; }
        if kind == b"IDAT" { idat = true; }
        if kind == b"IEND" { if len != 0 || end != bytes.len() { return None; } ended = true; }
        first = false; offset = end;
    }
    (idat && ended).then_some((bytes, w, h))
}
pub struct GeneratedImagePanel {
    scope: Option<Scope>, active: bool, generation: u64, closed: BTreeSet<u64>, tickets: Rc<Cell<u64>>,
    pending: BTreeMap<u64, Pending>, refresh_needed: bool, entries: Vec<Metadata>, selected: Option<String>,
    image: Option<Arc<RenderImage>>, palette: NativePalette, notice: String,
}
impl EventEmitter<GeneratedRequest> for GeneratedImagePanel {}
impl EventEmitter<GeneratedReference> for GeneratedImagePanel {}
impl GeneratedImagePanel {
    pub fn new(tickets: Rc<Cell<u64>>) -> Self {
        Self { scope: None, active: false, generation: 0, closed: BTreeSet::new(), tickets, pending: BTreeMap::new(), refresh_needed: false, entries: vec![],
            selected: None, image: None, palette: NativePalette::default(), notice: String::new() }
    }
    pub fn set_palette(&mut self, p: NativePalette, cx: &mut Context<Self>) { self.palette = p; cx.notify(); }
    pub fn busy(&self) -> bool { !self.pending.is_empty() }
    pub fn set_scope(&mut self, target: ConversationTarget, epoch: u64, selection: u64, active: bool, cx: &mut Context<Self>) {
        let scope = (target.valid() && target.session_path.is_some() && epoch > 0 && epoch <= SAFE
            && selection > 0 && selection <= SAFE).then_some(Scope { target, epoch, selection });
        let active = active && scope.as_ref().is_some_and(|s| !self.closed.contains(&s.epoch));
        if self.scope == scope && self.active == active { return; }
        self.invalidate(); self.scope = scope; self.active = active;
        if active { self.refresh(cx); } cx.notify();
    }
    fn invalidate(&mut self) {
        self.generation = self.generation.saturating_add(1); self.refresh_needed = true;
        self.entries.clear(); self.selected = None; self.image = None;
    }
    /// Parent calls only for a validated scoped native-generated-image event.
    /// Clear/retirement uses this same invalidation, never tool output replay.
    pub fn source_changed(&mut self, epoch: u64, target: &Value, cx: &mut Context<Self>) {
        if !self.active || !self.scope.as_ref().is_some_and(|s| s.epoch == epoch && s.target.wire(s.selection) == *target) { return; }
        self.invalidate(); self.refresh(cx); cx.notify();
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) { self.request(AgentMethod::GeneratedList, None, cx); }
    fn request(&mut self, method: AgentMethod, id: Option<String>, cx: &mut Context<Self>) {
        let Some(scope) = self.scope.clone().filter(|_| self.active && !self.busy() && self.generation < u64::MAX) else { return; };
        if id.as_ref().is_some_and(|id| !self.entries.iter().any(|m| &m.id == id)) { return; }
        let Some(ticket) = self.tickets.get().checked_add(1).filter(|t| *t <= SAFE) else { return; };
        self.tickets.set(ticket);
        let mut params = json!({"target":scope.target.wire(scope.selection)});
        if let Some(id) = &id { params["id"] = json!(id); }
        if method == AgentMethod::GeneratedPreview { self.selected = id.clone(); self.image = None; }
        if method == AgentMethod::GeneratedList { self.refresh_needed = false; }
        self.pending.insert(ticket, Pending { method, scope, generation: self.generation, id });
        cx.emit(GeneratedRequest { ticket, method, params }); cx.notify();
    }
    pub fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.pending.remove(&ticket) else { return false; };
        if self.active && self.scope.as_ref() == Some(&p.scope) && p.generation == self.generation {
            self.notice = "生成图请求未获准入；可明确刷新重试。".into();
        } else if self.active && self.refresh_needed { self.refresh(cx); }
        cx.notify(); true
    }
    pub fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self.closed.insert(epoch);
        self.pending.retain(|_, p| p.scope.epoch != epoch);
        if self.scope.as_ref().is_some_and(|s| s.epoch == epoch) { self.active = false; self.invalidate(); }
        cx.notify();
    }
    pub fn receive(&mut self, r: &Response, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.pending.get(&r.ticket) else { return false; };
        if p.method != r.method || p.scope.epoch != r.connection_epoch { return true; }
        let p = self.pending.remove(&r.ticket).unwrap();
        if !self.active || self.scope.as_ref() != Some(&p.scope) || p.generation != self.generation {
            if self.active && self.refresh_needed { self.refresh(cx); }
            cx.notify(); return true;
        }
        let target = p.scope.target.wire(p.scope.selection);
        let valid = r.result.as_ref().ok().is_some_and(|v| match p.method {
            AgentMethod::GeneratedList => { if let Some(entries) = list(v, &target) { self.entries = entries; true } else { false } },
            AgentMethod::GeneratedPreview => {
                if !exact(v, &["target", "id", "thumbnail"]) || v["target"] != target || v["id"].as_str() != p.id.as_deref()
                    || !self.entries.iter().any(|m| Some(m.id.as_str()) == p.id.as_deref()) { return false; }
                self.image = png_thumbnail(&v["thumbnail"]).and_then(|(bytes, w, h)| {
                    let image = Image::from_bytes(ImageFormat::Png, bytes).to_image_data(cx.svg_renderer()).ok()?;
                    let size = image.size(0);
                    (image.frame_count() == 1 && size.width.0 == w as i32 && size.height.0 == h as i32
                        && image.as_bytes(0)?.len() == w as usize * h as usize * 4).then_some(image)
                }); self.image.is_some()
            },
            AgentMethod::GeneratedReference => {
                if !exact(v, &["target", "id", "path", "mimeType"]) || v["target"] != target || v["mimeType"] != "image/png"
                    || v["id"].as_str() != p.id.as_deref() || !self.entries.iter().any(|m| Some(m.id.as_str()) == p.id.as_deref()) { return false; }
                let Some(path) = reference_path(&v["path"]) else { return false; };
                cx.emit(GeneratedReference { ticket: r.ticket, id: p.id.clone().unwrap(), path }); true
            }, _ => false,
        });
        self.notice = if valid { "原始版本未报告；引用仅插入路径，发送由用户触发。" } else { "生成图回执失效或请求失败；原草稿保留。" }.into();
        cx.notify(); true
    }
}
impl Render for GeneratedImagePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors(); let disabled = !self.active || self.busy();
        div().w_full().flex().flex_col().gap_2().text_size(px(11.)).text_color(rgb(c.muted))
            .child(div().flex().items_center().gap_2().child("生成图 · 私有来源")
                .child(theme::button("generated-refresh", "刷新", self.palette).disabled(disabled)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))))
            .children(self.entries.clone().into_iter().map(|m| {
                let preview = m.id.clone(); let reference = m.id.clone();
                div().flex().flex_col().gap_1().child(format!("{} · {}×{} · {} B · 请求 {}", m.id, m.width, m.height, m.bytes, m.model))
                    .child(div().flex().gap_2()
                        .child(theme::button(format!("generated-preview-{}", m.id), "预览", self.palette).disabled(disabled)
                            .on_click(cx.listener(move |this, _, _, cx| this.request(AgentMethod::GeneratedPreview, Some(preview.clone()), cx))))
                        .child(theme::button(format!("generated-reference-{}", m.id), "引用路径", self.palette).disabled(disabled)
                            .on_click(cx.listener(move |this, _, _, cx| this.request(AgentMethod::GeneratedReference, Some(reference.clone()), cx)))))
            }))
            .when_some(self.image.clone(), |view, image| view.child(img(image).w(px(192.)).h(px(192.))))
            .when(self.selected.is_some(), |view| view.child(theme::button("generated-preview-clear", "关闭预览", self.palette)
                .on_click(cx.listener(|this, _, _, cx| { this.image = None; this.selected = None; this.generation = this.generation.saturating_add(1); cx.notify(); }))))
            .child(self.notice.clone())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn opaque_metadata_rejects_extra_paths_and_duplicate_ids() {
        let m = json!({"id":"12345678-1234-4234-8234-123456789abc","width":1,"height":1,"byteLength":70,"requestedModel":"gpt-image-2","resolvedModel":null});
        assert!(metadata(&m).is_some()); let mut poisoned = m.clone(); poisoned["path"] = json!("out.png"); assert!(metadata(&poisoned).is_none());
        assert!(list(&json!({"target":{},"images":[m.clone(),m]}), &json!({})).is_none());
    }
    #[test] fn reference_is_literal_bounded_project_png() {
        assert_eq!(reference_path(&json!("assets/a b.png")), Some("assets/a b.png".into()));
        for p in ["../x.png", "/x.png", "https://x.png", "a\\x.png", "a/./x.png", "a\nx.png"] { assert!(reference_path(&json!(p)).is_none()); }
    }
    #[test] fn thumbnail_checks_crc_and_declared_dimensions() {
        let t = json!({"mimeType":"image/png","width":1,"height":1,"data":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR4nGNgAAIAAAUAAXpeqz8AAAAASUVORK5CYII="});
        assert!(png_thumbnail(&t).is_some()); let mut wrong = t.clone(); wrong["width"] = json!(512); assert!(png_thumbnail(&wrong).is_none());
    }
}
