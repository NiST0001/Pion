//! The viewport, grip hit tests, cable endpoints and drag previews share one transform.
use super::*;
use crate::controls::slider::{SliderInput, capture_pointer};
use gpui::{FontWeight, MouseButton, MouseDownEvent, PathBuilder, ScrollEvent, size};

const WIDTH: f32 = 212.;
const HEIGHT: f32 = 176.;
const PITCH: f32 = WIDTH + 70.;
const ROW: f32 = HEIGHT + 52.;
type Pos = Point<Pixels>;
fn pos(x: f32, y: f32) -> Pos { point(px(x), px(y)) }
fn scaled(p: Pos, factor: f32) -> Pos { point(p.x * factor, p.y * factor) }
fn origin(n: &Value) -> Pos {
    pos(n["x"].as_f64().unwrap_or_default() as f32, n["y"].as_f64().unwrap_or_default() as f32)
}

#[derive(Clone, Copy)]
pub(super) struct Camera { pub(super) scale: f32, pan: Pos }

impl Default for Camera {
    fn default() -> Self { Self { scale: 1., pan: pos(42., 48.) } }
}

impl Camera {
    fn world(self, p: Pos) -> Pos { scaled(p - self.pan, 1. / self.scale) }
    fn screen(self, p: Pos) -> Pos { scaled(p, self.scale) + self.pan }
    fn zoom(&mut self, at: Pos, factor: f32) {
        let anchor = self.world(at);
        self.scale = (self.scale * factor).clamp(0.25, 1.65);
        self.pan = at - scaled(anchor, self.scale);
    }
}

enum Gesture { Pan(Pos), Move(Pos), Wire { output: bool } }

pub(super) struct Drag {
    id: String,
    start: Pos,
    at: Pos,
    gesture: Gesture,
}

fn port(b: Bounds<Pixels>, output: bool) -> Pos {
    point(if output { b.right() } else { b.left() }, b.center().y)
}

fn near(a: Pos, b: Pos) -> bool {
    let d = a - b;
    d.x.abs() <= px(14.) && d.y.abs() <= px(15.)
}

impl Board {
    fn center(&self) -> Pos { self.rect.get().center() - self.rect.get().origin }

    fn bounds(&self, node: &Value) -> Bounds<Pixels> {
        let k = self.camera.scale;
        let mut world = origin(node);
        if let Some((key, p)) = &self.landing && key == id(node) { world = *p; }
        if let Some(Drag { gesture: Gesture::Move(base), id: key, start, at }) = &self.drag && key == id(node) {
            world = *base + scaled(*at - *start, 1. / k);
        }
        Bounds::new(self.camera.screen(world), size(px(WIDTH * k), px(HEIGHT * k)))
    }

    fn hit<'a>(&self, nodes: &'a [Value], selected: &str, at: Pos) -> Option<(&'a Value, Option<bool>)> {
        let pick = |node: &'a Value| {
            let b = self.bounds(node);
            let socket = [true, false].into_iter().find(|&out| near(port(b, out), at));
            (socket.is_some() || b.contains(&at)).then_some((node, socket))
        };
        nodes.iter().find(|n| id(n) == selected).and_then(pick).or_else(|| nodes.iter().rev().find_map(pick))
    }
}

fn tone(node: &Value, p: NativePalette) -> u32 {
    if p == NativePalette::Contrast { return p.colors().text; }
    match kind(node) { "video" => 0x89cfff, "audio" => 0x88dfbd, _ => 0xffbd77 }
}

impl CreationPanel {
    pub(super) fn add_node(&mut self, kind: &str, cx: &mut Context<Self>) {
        // Prefer the next column. Wrap to a free row instead of piling cards up.
        let cols = (((self.board.rect.get().size.width.as_f32() / self.board.camera.scale) + 8.) / PITCH).floor().max(1.) as usize;
        let corner = self.board.camera.world(pos(36., 44.));
        let mut i = 0;
        let at = loop {
            let at = corner + pos((i % cols) as f32 * PITCH, (i / cols) as f32 * ROW);
            if self.node_list().iter().all(|node| {
                let d = origin(node) - at;
                d.x.abs() >= px(WIDTH + 24.) || d.y.abs() >= px(HEIGHT + 16.)
            }) { break at; }
            i += 1;
        };
        let key = uid();
        self.select_node(&key);
        let end = self.board.camera.screen(at + pos(WIDTH, HEIGHT));
        let area = self.board.rect.get().size;
        self.board.frame_all = end.y > area.height - px(12.) || end.x > area.width - px(12.);
        self.node_edit(Some(json!({"op":"add", "id":key, "kind":kind, "x":at.x.as_f32(), "y":at.y.as_f32()})), cx);
    }

    pub(super) fn fit_nodes(&mut self) {
        self.board.frame_all = false;
        let Some(first) = self.node_list().first() else { self.board.camera = Camera::default(); return };
        let mut lo = origin(first);
        let mut hi = lo;
        for p in self.node_list().iter().map(origin) {
            lo = point(lo.x.min(p.x), lo.y.min(p.y));
            hi = point(hi.x.max(p.x), hi.y.max(p.y));
        }
        hi += pos(WIDTH, HEIGHT);
        let s = self.board.rect.get().size;
        let span = hi - lo;
        let scale = ((s.width - px(72.)) / span.x).min((s.height - px(72.)) / span.y).clamp(0.25, 1.);
        self.board.camera = Camera { scale, pan: self.board.center() - scaled(lo + hi, scale * 0.5) };
    }

    pub(super) fn zoom_board(&mut self, factor: f32) { self.board.camera.zoom(self.board.center(), factor); }

    fn board_scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.prevent_default();
        cx.stop_propagation();
        if !self.enabled || self.board.drag.is_some() { return; }
        let d = event.delta.pixel_delta(window.line_height());
        if event.modifiers.shift || d.x.abs() > d.y.abs() {
            self.board.camera.pan.x += if d.x == px(0.) { d.y } else { d.x };
        } else {
            let at = event.position - self.board.rect.get().origin;
            self.board.camera.zoom(at, (d.y.as_f32() * 0.0026).exp());
        }
        cx.notify();
    }

    fn press_node(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        let start = e.position - self.board.rect.get().origin;
        let (key, gesture) = match self.board.hit(self.node_list(), &self.selected, start) {
            Some((n, socket)) => (id(n).to_owned(), socket.map_or_else(|| Gesture::Move(origin(n)), |output| Gesture::Wire { output })),
            None => (String::new(), Gesture::Pan(self.board.camera.pan)),
        };
        if !key.is_empty() { self.select_node(&key); }
        self.board.drag = Some(Drag { id: key, start, at: start, gesture });
        cx.notify();
    }

    fn board_input(&mut self, input: SliderInput, pointer: Pos, cx: &mut Context<Self>) -> bool {
        let Some(mut drag) = self.board.drag.take() else { return false };
        let rect = self.board.rect.get();
        drag.at = pointer - rect.origin;
        let delta = drag.at - drag.start;
        let moved = delta.x.abs().max(delta.y.abs()) >= px(3.);
        if let Gesture::Pan(base) = drag.gesture {
            self.board.camera.pan = if input == SliderInput::Cancel { base } else { base + delta };
        }
        if matches!(input, SliderInput::Preview(_)) {
            self.board.drag = Some(drag);
        } else if input != SliderInput::Cancel && self.ready() && rect.contains(&pointer) {
            match drag.gesture {
                Gesture::Pan(_) if !moved => self.select_node(""),
                Gesture::Move(base) if moved => {
                    let at = base + scaled(delta, 1. / self.board.camera.scale);
                    self.board.landing = Some((drag.id.clone(), at));
                    self.node_edit(Some(json!({"op":"move","id":drag.id,"x":at.x.as_f32(),"y":at.y.as_f32()})), cx);
                }
                Gesture::Wire { output } if moved => {
                    if let Some((n, socket)) = self.board.hit(self.node_list(), &self.selected, drag.at)
                        && drag.id != id(n) && socket != Some(output) {
                        let (from, to) = if output { (drag.id, id(n).to_owned()) } else { (id(n).to_owned(), drag.id) };
                        self.select_node(&to);
                        self.node_edit(Some(json!({"op":"connect", "id":to, "from":from})), cx);
                    }
                }
                _ => {}
            }
        }
        if self.board.drag.is_none() && self.board.waiting_for_save() && self.ready() {
            self.flush_properties(cx);
        }
        cx.notify();
        true
    }

    fn wiring(&self) -> Vec<(Pos, Pos, u32, bool)> {
        let nodes = self.node_list();
        let pins: BTreeMap<_, _> = nodes.iter().map(|n| (id(n), (self.board.bounds(n), tone(n, self.palette)))).collect();
        let mut lines = Vec::new();
        for n in nodes {
            let end = port(pins[id(n)].0, false);
            for key in rows(&n["inputs"]).iter().map(label) {
                if let Some(&(start, color)) = pins.get(key) {
                    lines.push((port(start, true), end, color, self.selected == key || self.selected == id(n)));
                }
            }
        }
        if let Some(Drag { id, at, gesture: Gesture::Wire { output }, .. }) = &self.board.drag
            && let Some(&(b, _)) = pins.get(id.as_str()) {
            let (a, b) = if *output { (port(b, true), *at) } else { (*at, port(b, false)) };
            lines.push((a, b, self.palette.selection_ink(), true));
        }
        lines
    }

    pub(super) fn node_board(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let p = self.palette;
        let owner = cx.weak_entity();
        let rect = self.board.rect.clone();
        let camera = self.board.camera;
        let lines = self.wiring();
        let surface = canvas(move |b, window, _| {
            if rect.replace(b).size != b.size { window.request_animation_frame(); }
        }, move |b, _, window, _| {
            grid(b, camera, p, window);
            for (a, end, color, active) in lines { cable(b, a, end, color, active, window); }
            capture_pointer(window, move |input, at, cx|
                owner.update(cx, |this, cx| this.board_input(input, at, cx)).unwrap_or(false));
        }).absolute().inset_0().size_full();
        let focus = window.use_keyed_state("node-canvas-focus", cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
        let keys = focus.clone();
        let mut graph = div().id("node-canvas").relative().flex_1().min_w_0().min_h_0().overflow_hidden()
            .rounded(px(16.)).bg(gpui::rgba(if p == NativePalette::Contrast { 0x000000ff } else { 0x101216ad }))
            .track_focus(&focus).tab_stop(true).role(gpui::Role::Group).aria_label("节点画布")
            .capture_any_mouse_down(cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                if e.button != MouseButton::Left || !this.ready() { return; }
                window.focus(&focus, cx);
                this.press_node(e, cx);
                cx.stop_propagation();
            })).on_scroll(cx.listener(Self::board_scroll))
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                let mods = event.keystroke.modifiers;
                if !keys.is_focused(window) || !this.ready() || event.prefer_character_input || mods.function || mods.alt { return; }
                let command = (mods.control ^ mods.platform) && !event.is_held;
                match event.keystroke.key.as_str() {
                    "escape" => if let Some(drag) = this.board.drag.take() {
                        if let Gesture::Pan(base) = drag.gesture { this.board.camera.pan = base; }
                        if this.board.waiting_for_save() { this.flush_properties(cx); }
                    } else { this.select_node(""); },
                    _ if this.board.drag.is_some() => return,
                    "z" if command && !mods.shift && this.data["canUndo"] == true => this.send("undo", json!({}), cx),
                    "z" | "y" if command && this.data["canRedo"] == true && (event.keystroke.key == "z") == mods.shift =>
                        this.send("redo", json!({}), cx),
                    _ if mods.control || mods.platform || mods.shift && event.keystroke.key != "+" => return,
                    "delete" | "backspace" if !event.is_held => this.remove_node(cx),
                    "0" => this.fit_nodes(), "-" => this.zoom_board(0.8), "=" | "+" => this.zoom_board(1.25),
                    _ => return,
                }
                cx.stop_propagation(); cx.notify();
            })).child(surface);
        let nodes = self.node_list();
        if nodes.is_empty() {
            return graph.flex().flex_col().items_center().justify_center().gap_2()
                .child(studio::heading("从一个节点开始"))
                .child(studio::caption("在上方添加图像、视频或音频", p));
        }
        let assets: BTreeMap<_, _> = rows(&self.data["project"]["assets"]).iter().map(|a| (id(a), a)).collect();
        let clip = Bounds::new(Pos::default(), self.board.rect.get().size);
        let selected = nodes.iter().position(|n| id(n) == self.selected);
        for i in (0..nodes.len()).filter(|&i| Some(i) != selected).chain(selected) {
            let node = &nodes[i];
            let b = self.board.bounds(node);
            if !clip.is_empty() && clip.intersect(&b).is_empty() { continue; }
            let asset = assets.get(label(&self.data["nodeOutputs"][id(node)])).copied();
            graph = graph.child(self.node_card(i, b, asset, window, cx));
        }
        graph
    }

    fn node_card(&self, index: usize, b: Bounds<Pixels>, asset: Option<&Value>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let n = &self.node_list()[index];
        let key = id(n);
        let selected = self.selected == key;
        let p = self.palette;
        let k = self.board.camera.scale;
        let color = tone(n, p);
        let title = title(n, index);
        let element = ElementId::from(format!("node-card-{key}"));
        let head = div().flex().w_full().justify_between().items_center().gap_1().flex_none()
            .text_size(px((16. * k).max(11.))).line_height(px((21. * k).max(13.)))
            .text_color(rgb(if selected { p.selection_ink() } else { color })).font_weight(FontWeight::SEMIBOLD)
            .child(if selected { format!("✓ {title}") } else { title.clone() });
        let service = if n["assetId"].is_string() { "素材" } else { providers::title(label(&n["settings"]["provider"])) };
        let head = head.when(k >= 0.65, |d| d.child(div().text_size(px(13. * k)).text_color(rgb(p.colors().muted)).child(service.to_owned())));
        let h = 103. * k;
        let preview = studio::media_well().h(px(h)).flex_none();
        let preview = if let Some(a) = asset && kind(n) == "video" && self.board.drag.is_none() {
            let slot = Bounds::new(self.board.rect.get().origin + b.origin, b.size);
            preview.child(self.hover_thumb(a, slot, (WIDTH - 20.) * k, h, window, cx))
        } else if let Some(path) = asset.and_then(|a| a["thumbnail"].as_str()) {
            preview.child(self.thumb(path, (WIDTH - 20.) * k, h))
        } else if kind(n) == "audio" {
            let samples = asset.map(|a| rows(&a["waveform"])).unwrap_or_default();
            if samples.is_empty() { preview.text_color(rgb(color)).text_size(px(28. * k)).child("♪") }
            else { preview.px_2().child(assets::waveform(samples, color, h * 0.75)) }
        } else if k >= 0.5 { preview.child(studio::media_mark(kind(n) == "video", p)) } else { preview };
        let text = asset.map(|a| label(&a["name"])).or_else(|| self.board.drafts.get(key).map(String::as_str))
            .unwrap_or_else(|| label(&n["prompt"])).lines().next().unwrap_or("待创作");
        let foot = div().w_full().min_w_0().truncate().text_size(px(14. * k)).line_height(px(19. * k)).child(text.to_owned());
        let button = style::selection_card(Button::new(element.clone()).cursor_pointer().accessibility_label(title), selected, p)
            .rounded(px(15. * k)).p(px(10. * k)).text_left();
        let target = key.to_owned();
        let card = style::selection_feedback(button, element, self.wire.scope().epoch, self.ready(), 15. * k, p, window, cx)
            .child(head).child(preview).when(k >= 0.5, |d| d.child(foot))
            .on_click(cx.listener(move |this, event, _, cx| {
                if this.ready() && matches!(event, ClickEvent::Keyboard(_) | ClickEvent::Touch(_)) {
                    this.select_node(&target);
                    cx.notify();
                }
            })).with_images();
        let mut box_ = div().absolute().left(b.left()).top(b.top()).w(b.size.width).h(b.size.height).child(card);
        for output in [false, true] {
            let pin = port(b, output) - b.origin;
            box_ = box_.child(div().absolute().left(pin.x - px(8.)).top(pin.y - px(8.)).size(px(16.)).rounded_full()
                .cursor(gpui::CursorStyle::Crosshair).bg(rgb(0x191a1b)).border_2().border_color(rgb(color))
                .when(output, |d| d.flex().items_center().justify_center().child(div().rounded_full().size(px(7.)).bg(rgb(color)))));
        }
        box_
    }
}

fn grid(b: Bounds<Pixels>, camera: Camera, p: NativePalette, window: &mut Window) {
    if p == NativePalette::Contrast { return; }
    let mut pitch = 32. * camera.scale;
    while pitch < 22. { pitch *= 2.; }
    let mut dots = PathBuilder::stroke(px(1.6));
    let mut y = camera.pan.y.as_f32().rem_euclid(pitch);
    while y < b.size.height.as_f32() {
        let mut x = camera.pan.x.as_f32().rem_euclid(pitch);
        while x < b.size.width.as_f32() {
            dots.move_to(b.origin + pos(x, y));
            dots.line_to(b.origin + pos(x + 1.6, y));
            x += pitch;
        }
        y += pitch;
    }
    if let Ok(path) = dots.build() { window.paint_path(path, gpui::rgba(0xffffff38)); }
}

fn cable(b: Bounds<Pixels>, a: Pos, end: Pos, color: u32, active: bool, window: &mut Window) {
    let bend = ((end.x - a.x).abs() * 0.45).clamp(px(36.), px(180.));
    if a.x.min(end.x) - bend > b.size.width || a.x.max(end.x) + bend < px(0.)
        || a.y.min(end.y) > b.size.height || a.y.max(end.y) < px(0.) { return; }
    let arm = point(bend, px(0.));
    let (a, end) = (b.origin + a, b.origin + end);
    let mut line = PathBuilder::stroke(px(if active { 2.8 } else { 2. }));
    line.move_to(a);
    if end.x <= a.x && (end.y - a.y).abs() < px(HEIGHT * 0.6) {
        // Loop back through the gutter rather than crossing both media wells.
        let inset = point(px(56.), px(0.));
        let y = a.y.max(end.y) + px(HEIGHT * 0.62);
        let (right, left) = (point(a.x, y), point(end.x, y));
        line.cubic_bezier_to(right, a + inset, right + inset);
        line.line_to(left);
        line.cubic_bezier_to(end, left - inset, end - inset);
    } else { line.cubic_bezier_to(end, a + arm, end - arm); }
    line.move_to(end - pos(18., 5.));
    line.line_to(end - pos(11., 0.));
    line.line_to(end - pos(18., -5.));
    let mut ink = rgb(color);
    if !active { ink.a = 0.75; }
    if let Ok(path) = line.build() { window.paint_path(path, ink); }
}
