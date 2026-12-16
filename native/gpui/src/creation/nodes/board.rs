//! The viewport, grip hit tests, cable endpoints and drag previews share one transform.
use super::*;
use crate::controls::slider::{SliderInput, capture_pointer_for};
use gpui::{FontWeight, MouseButton, MouseDownEvent, PathBuilder, ScrollEvent, size};

const WIDTH: f32 = 212.;
const HEIGHT: f32 = 176.;
const PITCH: f32 = WIDTH + 70.;
const ROW: f32 = HEIGHT + 52.;
type Pos = Point<Pixels>;
fn pos(x: f32, y: f32) -> Pos { point(px(x), px(y)) }
fn scaled(p: Pos, factor: f32) -> Pos { point(p.x * factor, p.y * factor) }
fn overlaps(a: Pos, b: Pos) -> bool {
    let d = a - b;
    d.x.abs() < px(WIDTH + 24.) && d.y.abs() < px(HEIGHT + 16.)
}
fn move_to(key: &str, at: Pos) -> Value {
    json!({"op":"move","id":key,"x":at.x.as_f32(),"y":at.y.as_f32()})
}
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

enum Gesture { Pan(Pos), Marquee, Move, Wire { output: bool } }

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
        let mut world = self.landing.get(id(node)).copied().unwrap_or_else(|| origin(node));
        if let Some(Drag { gesture: Gesture::Move, id: key, start, at }) = &self.drag
            && (key == id(node) || self.group.contains(id(node))) {
            world += scaled(*at - *start, 1. / k);
        }
        Bounds::new(self.camera.screen(world), size(px(WIDTH * k), px(HEIGHT * k)))
    }

    // Card and editor share the same pan, zoom, drag preview and pending move.
    // Keep the text at screen scale and leave the wire's drop targets clear.
    pub(super) fn editor_anchor(&self, node: &Value) -> Option<Bounds<Pixels>> {
        if matches!(&self.drag, Some(Drag { gesture: Gesture::Wire { .. } | Gesture::Marquee, .. })) { return None; }
        let b = self.bounds(node);
        let viewport = Bounds::new(Pos::default(), self.rect.get().size);
        (!viewport.intersect(&b).is_empty()).then_some(b)
    }

    fn button(&self) -> MouseButton {
        match &self.drag {
            Some(Drag { gesture: Gesture::Pan(_), .. }) => MouseButton::Middle,
            _ => MouseButton::Left,
        }
    }

    fn marquee(&self) -> Option<Bounds<Pixels>> {
        let Drag { gesture: Gesture::Marquee, start, at, .. } = self.drag.as_ref()? else { return None };
        Some(selection_box(*start, *at))
    }
}

fn selection_box(a: Pos, b: Pos) -> Bounds<Pixels> {
    Bounds::from_corners(point(a.x.min(b.x), a.y.min(b.y)), point(a.x.max(b.x), a.y.max(b.y)))
}

fn tone(node: &Value, p: NativePalette) -> u32 {
    if p == NativePalette::Contrast { return p.colors().text; }
    match kind(node) { "video" => 0x89cfff, "audio" => 0x88dfbd, _ => 0xffbd77 }
}

impl CreationPanel {
    fn paint_order(&self) -> impl DoubleEndedIterator<Item = (usize, &Value)> {
        let items = self.visible_items();
        let front = items.clone().find(|(_, n)| id(n) == self.selected);
        items.filter(|(_, n)| id(n) != self.selected).chain(front)
    }

    fn node_at(&self, at: Pos) -> Option<(&Value, Option<bool>)> {
        self.paint_order().rev().find_map(|(_, node)| {
            let b = self.board.bounds(node);
            let socket = [true, false].into_iter().find(|&out| kind(node) != "folder" && near(port(b, out), at));
            (socket.is_some() || b.contains(&at)).then_some((node, socket))
        })
    }

    pub(super) fn add_node(&mut self, kind: &str, cx: &mut Context<Self>) {
        // Prefer the next column. Wrap to a free row instead of piling cards up.
        let cols = (((self.board.rect.get().size.width.as_f32() / self.board.camera.scale) + 8.) / PITCH).floor().max(1.) as usize;
        let corner = self.board.camera.world(pos(36., 44.));
        let mut i = 0;
        let at = loop {
            let at = corner + pos((i % cols) as f32 * PITCH, (i / cols) as f32 * ROW);
            if self.visible_items().all(|(_, node)| !overlaps(origin(node), at)) { break at; }
            i += 1;
        };
        self.insert_item(kind, at, None, cx);
    }

    pub(super) fn insert_item(&mut self, kind: &str, at: Pos, folder_name: Option<&str>, cx: &mut Context<Self>) {
        let key = uid();
        let mut add = json!({"op":"add", "id":key, "kind":kind, "x":at.x.as_f32(), "y":at.y.as_f32()});
        if !self.board.folder.is_empty() { add["folderId"] = json!(self.board.folder); }
        let mut edits = Vec::new();
        if let Some(name) = folder_name {
            add["name"] = json!(name);
            edits.extend(self.selected_ids().map(|id| json!({"op":"set","id":id,"folderId":key})));
        }
        self.select_node(&key);
        let end = self.board.camera.screen(at + pos(WIDTH, HEIGHT));
        let area = self.board.rect.get().size;
        self.board.frame_all = end.y > area.height - px(12.) || end.x > area.width - px(12.);
        self.node_edit(std::iter::once(add).chain(edits), cx);
    }

    // A folder can occupy the exact position of its contents. Keep their relative
    // layout, shifting the whole group only when it would cover a destination card.
    fn arrange_incoming<'a>(incoming: impl Iterator<Item = (usize, &'a Value)>, occupied: &mut Vec<Pos>, edits: &mut Vec<Value>) {
        let incoming = incoming.map(|(_, n)| (id(n), origin(n))).collect::<Vec<_>>();
        let mut shift = Pos::default();
        if incoming.iter().any(|(_, at)| occupied.iter().any(|&other| overlaps(*at, other))) {
            let left = incoming.iter().map(|(_, p)| p.x).min().unwrap();
            shift.x = occupied.iter().map(|p| p.x).max().unwrap() + px(PITCH) - left;
            edits.extend(incoming.iter().map(|(key, at)| move_to(key, *at + shift)));
        }
        occupied.extend(incoming.into_iter().map(|(_, at)| at + shift));
    }

    pub(super) fn place_items(&mut self, folder: &str, cx: &mut Context<Self>) {
        let mut edits = self.selected_ids().map(|id| json!({"op":"set","id":id,"folderId":folder})).collect::<Vec<_>>();
        let mut occupied = items(&self.data["project"], folder).map(|(_, n)| origin(n)).collect();
        Self::arrange_incoming(self.visible_items().filter(|(_, n)| self.picked(id(n))), &mut occupied, &mut edits);
        self.node_edit(edits, cx);
    }

    pub(super) fn remove_node(&mut self, cx: &mut Context<Self>) {
        let mut edits = self.selected_ids().map(|id| json!({"op":"remove", "id":id})).collect::<Vec<_>>();
        if edits.is_empty() { return; }
        let mut occupied: Vec<_> = self.visible_items().filter(|(_, n)| !self.picked(id(n))).map(|(_, n)| origin(n)).collect();
        let remaining = occupied.len();
        for f in rows(&self.data["project"]["nodeFolders"]).iter().filter(|f| self.picked(id(f))) {
            Self::arrange_incoming(items(&self.data["project"], id(f)), &mut occupied, &mut edits);
        }
        self.board.frame_all = occupied.len() > remaining;
        self.node_edit(edits, cx);
    }

    pub(super) fn fit_nodes(&mut self) {
        self.board.frame_all = false;
        let Some((_, first)) = self.visible_items().next() else { self.board.camera = Camera::default(); return };
        let mut lo = origin(first);
        let mut hi = lo;
        for p in self.visible_items().map(|(_, n)| origin(n)) {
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
        let (key, gesture) = if e.button == MouseButton::Middle {
            (String::new(), Gesture::Pan(self.board.camera.pan))
        } else if let Some((n, socket)) = self.node_at(start) {
            let key = id(n).to_owned();
            if kind(n) == "folder" && e.click_count == 2 {
                self.visit_folder(&key);
                cx.notify();
                return;
            }
            let gesture = socket.map_or(Gesture::Move, |output| Gesture::Wire { output });
            if socket.is_some() || !self.board.group.contains(&key) { self.select_node(&key); }
            (key, gesture)
        } else { (String::new(), Gesture::Marquee) };
        if key.is_empty() { self.picker.retire(); }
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
                Gesture::Marquee => {
                    let area = selection_box(drag.start, drag.at);
                    let keys = self.visible_items().filter(|(_, n)| moved && !area.intersect(&self.board.bounds(n)).is_empty())
                        .map(|(_, n)| id(n).to_owned()).collect();
                    self.select_items(keys);
                }
                Gesture::Move if moved => {
                    let shift = scaled(delta, 1. / self.board.camera.scale);
                    self.board.landing = self.visible_items().filter(|(_, n)| self.picked(id(n)))
                        .map(|(_, n)| (id(n).to_owned(), origin(n) + shift)).collect();
                    let moves = self.board.landing.iter().map(|(key, at)| move_to(key, *at)).collect::<Vec<_>>();
                    self.node_edit(moves, cx);
                }
                Gesture::Move => self.select_node(&drag.id),
                Gesture::Wire { output } if moved => {
                    if let Some((n, socket)) = self.node_at(drag.at)
                        && kind(n) != "folder" && drag.id != id(n) && socket != Some(output) {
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
        let nodes = self.visible_items().map(|(_, n)| n).filter(|n| kind(n) != "folder");
        let pins: BTreeMap<_, _> = nodes.clone().map(|n| (id(n), (self.board.bounds(n), tone(n, self.palette)))).collect();
        let mut lines = Vec::new();
        for n in nodes {
            let end = port(pins[id(n)].0, false);
            for key in rows(&n["inputs"]).iter().map(label) {
                if let Some(&(start, color)) = pins.get(key) {
                    lines.push((port(start, true), end, color, self.picked(key) || self.picked(id(n))));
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
            let panel = owner.clone();
            capture_pointer_for(window, move |cx| panel.upgrade().map_or(MouseButton::Left, |p| p.read(cx).board.button()),
                move |input, at, cx| owner.update(cx, |this, cx| this.board_input(input, at, cx)).unwrap_or(false));
        }).absolute().inset_0().size_full();
        let focus = window.use_keyed_state("node-canvas-focus", cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
        let keys = focus.clone();
        let mut graph = div().id("node-canvas").relative().flex_1().min_w_0().min_h_0().overflow_hidden()
            .rounded(px(16.)).bg(gpui::rgba(if p == NativePalette::Contrast { 0x000000ff } else { 0x101216ad }))
            .track_focus(&focus).tab_stop(true).role(gpui::Role::Group).aria_label("节点画布")
            .capture_any_mouse_down(cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                if !this.ready() || this.board.drag.is_some() { return; }
                if this.board.menu.is_some() { this.close_node_menu(); }
                if e.button == MouseButton::Right {
                    if this.settings_composing(window, cx) { return; }
                    let at = e.position - this.board.rect.get().origin;
                    let (key, world) = this.node_at(at).map(|(node, _)| (id(node).to_owned(), origin(node)))
                        .unwrap_or_else(|| (String::new(), this.board.camera.world(at)));
                    if key.is_empty() || !this.picked(&key) { this.select_node(&key); }
                    this.open_node_menu(&focus, e.position, world, window, cx);
                    return;
                }
                if !matches!(e.button, MouseButton::Left | MouseButton::Middle) { return; }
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
        if self.visible_items().next().is_none() {
            return graph.flex().flex_col().items_center().justify_center().gap_2()
                .child(studio::heading("从一个节点开始"))
                .child(studio::caption("右键添加节点或文件夹", p));
        }
        let assets: BTreeMap<_, _> = rows(&self.data["project"]["assets"]).iter().map(|a| (id(a), a)).collect();
        let clip = Bounds::new(Pos::default(), self.board.rect.get().size);
        for (i, node) in self.paint_order() {
            let b = self.board.bounds(node);
            if !clip.is_empty() && clip.intersect(&b).is_empty() { continue; }
            let asset = assets.get(label(&self.data["nodeOutputs"][id(node)])).copied();
            graph = graph.child(self.node_card((i, node), b, asset, window, cx));
        }
        if let Some(area) = self.board.marquee() {
            let ink = rgb(p.selection_ink());
            graph = graph.child(div().absolute().left(area.left()).top(area.top()).w(area.size.width).h(area.size.height)
                .bg(ink.opacity(0.14)).border_1().border_color(ink));
        }
        graph
    }

    fn node_card(&self, (index, n): (usize, &Value), b: Bounds<Pixels>, asset: Option<&Value>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let key = id(n);
        let selected = self.board.marquee().map_or_else(|| self.picked(key), |area| !area.intersect(&b).is_empty());
        let p = self.palette;
        let k = self.board.camera.scale;
        let color = tone(n, p);
        let title = title(n, index);
        let element = ElementId::from(format!("node-card-{key}"));
        let head = div().flex().w_full().justify_between().items_center().gap_1().flex_none()
            .text_size(px((16. * k).max(11.))).line_height(px((21. * k).max(13.)))
            .text_color(rgb(if selected { p.selection_ink() } else { color })).font_weight(FontWeight::SEMIBOLD)
            .child(div().min_w_0().truncate().child(if selected { format!("✓ {title}") } else { title.clone() }));
        let folder = kind(n) == "folder";
        let service = if folder { "文件夹" } else if n["assetId"].is_string() { "素材" }
            else { providers::title(label(&n["settings"]["provider"])) };
        let head = head.when(k >= 0.65, |d| d.child(div().text_size(px(13. * k)).text_color(rgb(p.colors().muted)).child(service.to_owned())));
        let h = 103. * k;
        let preview = studio::media_well().h(px(h)).flex_none();
        let preview = if folder {
            let count = items(&self.data["project"], key).count();
            preview.gap_1().child(crate::sidebar::entry_icon(true))
                .when(k >= 0.55, |d| d.text_size(px(15. * k)).child(format!("{count} 项")))
        } else if let Some(a) = asset && kind(n) == "video" && self.board.drag.is_none() {
            let slot = Bounds::new(self.board.rect.get().origin + b.origin, b.size);
            preview.child(self.hover_thumb(a, slot, (WIDTH - 20.) * k, h, window, cx))
        } else if let Some(path) = asset.and_then(|a| a["thumbnail"].as_str()) {
            preview.child(self.thumb(path, (WIDTH - 20.) * k, h))
        } else if kind(n) == "audio" {
            let samples = asset.map(|a| rows(&a["waveform"])).unwrap_or_default();
            if samples.is_empty() { preview.text_color(rgb(color)).text_size(px(28. * k)).child("♪") }
            else { preview.px_2().child(assets::waveform(samples, color, h * 0.75)) }
        } else if k >= 0.5 { preview.child(studio::media_mark(kind(n) == "video", p)) } else { preview };
        let text = if folder { Some("双击打开") } else { asset.map(|a| label(&a["name"])) }
            .or_else(|| self.board.drafts.get(key).map(String::as_str))
            .unwrap_or_else(|| label(&n["prompt"])).lines().next().unwrap_or("待创作");
        let foot = div().w_full().min_w_0().truncate().text_size(px(14. * k)).line_height(px(19. * k)).child(text.to_owned());
        let button = style::selection_card(Button::new(element.clone()).cursor_pointer().accessibility_label(title), selected, p)
            .rounded(px(15. * k)).p(px(10. * k)).text_left();
        let target = key.to_owned();
        let card = style::selection_feedback(button, element, self.wire.scope().epoch, self.ready(), 15. * k, p, window, cx)
            .child(head).child(preview).when(k >= 0.5, |d| d.child(foot))
            .on_click(cx.listener(move |this, event, _, cx| {
                if this.ready() && matches!(event, ClickEvent::Keyboard(_) | ClickEvent::Touch(_)) {
                    if folder { this.visit_folder(&target); } else { this.select_node(&target); }
                    cx.notify();
                }
            })).with_images();
        let mut box_ = div().absolute().left(b.left()).top(b.top()).w(b.size.width).h(b.size.height).child(card);
        if folder { return box_; }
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
