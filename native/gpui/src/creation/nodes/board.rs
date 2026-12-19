//! The viewport, grip hit tests, cable endpoints and drag previews share one transform.
use super::*;
use crate::controls::slider::{SliderInput, capture_pointer_for};
use gpui::{FontWeight, MouseButton, MouseDownEvent, PathBuilder, ScrollEvent, size};

// Two logical pixels per canvas unit at 100%. Scale positions and sizes together
// so existing canvases keep their spacing, including inside nested folders.
pub(super) const ACTUAL_SIZE: f32 = 2.;
const WIDTH: f32 = 212.;
const HEIGHT: f32 = 176.;
const PITCH: f32 = WIDTH + 70.;
const ROW: f32 = HEIGHT + 52.;
type Pos = Point<Pixels>;
fn pos(x: f32, y: f32) -> Pos { point(px(x), px(y)) }
fn scaled(p: Pos, factor: f32) -> Pos { point(p.x * factor, p.y * factor) }
type Rect = Bounds<Pixels>;
fn item_rect(node: &Value) -> Rect {
    let w = node["width"].as_f64().map_or(WIDTH, |v| v as f32);
    let h = node["height"].as_f64().map_or(HEIGHT, |v| v as f32);
    Rect::new(origin(node), size(px(w), px(h)))
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.left() < b.right() + px(24.) && a.right() + px(24.) > b.left()
        && a.top() < b.bottom() + px(16.) && a.bottom() + px(16.) > b.top()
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
    fn default() -> Self { Self { scale: ACTUAL_SIZE, pan: pos(42., 48.) } }
}

impl Camera {
    fn fit(cards: impl Iterator<Item = Rect>, area: gpui::Size<Pixels>, margin: f32, max: f32) -> Self {
        let Some(span) = cards.reduce(|a, b| a.union(&b)) else { return Self::default() };
        let fit = |room: Pixels, extent: Pixels| (room - px(margin * 2.)).max(px(1.)) / extent;
        let scale = fit(area.width, span.size.width).min(fit(area.height, span.size.height)).min(max);
        let center = point(area.width / 2., area.height / 2.);
        Self { scale, pan: center - scaled(span.center(), scale) }
    }

    fn project(self, b: Rect) -> Rect {
        Rect::new(self.screen(b.origin), size(b.size.width * self.scale, b.size.height * self.scale))
    }

    fn world(self, p: Pos) -> Pos { scaled(p - self.pan, 1. / self.scale) }
    fn screen(self, p: Pos) -> Pos { scaled(p, self.scale) + self.pan }
    fn zoom(&mut self, at: Pos, factor: f32) {
        let anchor = self.world(at);
        self.scale = (self.scale * factor).clamp(self.scale.min(0.25), ACTUAL_SIZE * 1.65);
        self.pan = at - scaled(anchor, self.scale);
    }
}

#[derive(Clone, Copy)]
struct Grip { left: bool, top: bool }

impl Grip {
    const CORNERS: [Self; 4] = [
        Self { left: true, top: true }, Self { left: false, top: true },
        Self { left: true, top: false }, Self { left: false, top: false },
    ];

    fn hit(self, b: Rect) -> Rect {
        let side = px(21.).min(b.size.width * 0.3).min(b.size.height * 0.3);
        let x = if self.left { b.left() } else { b.right() - side };
        let y = if self.top { b.top() } else { b.bottom() - side };
        Rect::new(point(x, y), size(side, side))
    }

    fn resize(self, b: Rect, delta: Pos) -> Rect {
        let axis = |lo: Pixels, hi: Pixels, by: Pixels, before: bool, min: Pixels| {
            if before { ((lo + by).min(hi - min), hi) } else { (lo, (hi + by).max(lo + min)) }
        };
        let (x, right) = axis(b.left(), b.right(), delta.x, self.left, px(WIDTH / 2.));
        let (y, bottom) = axis(b.top(), b.bottom(), delta.y, self.top, px(HEIGHT / 2.));
        Rect::from_corners(point(x, y), point(right, bottom))
    }
}

enum Gesture { Pan(Pos), Marquee, Move, Resize(Grip), Wire { output: bool } }

pub(super) struct Drag {
    id: String,
    start: Pos,
    at: Pos,
    gesture: Gesture,
    // A click releases the button but keeps the wire attached to the pointer.
    button: Option<MouseButton>,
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

    fn placement(&self, node: &Value, drag: Option<&Drag>) -> Rect {
        let mut rect = self.landing.get(id(node)).copied().unwrap_or_else(|| item_rect(node));
        if let Some(drag) = drag {
            let shift = scaled(drag.at - drag.start, 1. / self.camera.scale);
            match drag.gesture {
                Gesture::Move if drag.id == id(node) || self.group.contains(id(node)) => rect.origin += shift,
                Gesture::Resize(grip) if drag.id == id(node) => rect = grip.resize(rect, shift),
                _ => {}
            }
        }
        rect
    }

    fn bounds(&self, node: &Value) -> Rect {
        self.camera.project(self.placement(node, self.drag.as_ref()))
    }

    // Card and editor share the same pan, zoom, drag preview and pending move.
    // Keep the text at screen scale and leave the wire's drop targets clear.
    pub(super) fn editor_anchor(&self, node: &Value) -> Option<Bounds<Pixels>> {
        if matches!(&self.drag, Some(Drag { gesture: Gesture::Wire { .. } | Gesture::Marquee | Gesture::Resize(_), .. })) { return None; }
        let b = self.bounds(node);
        let viewport = Bounds::new(Pos::default(), self.rect.get().size);
        (!viewport.intersect(&b).is_empty()).then_some(b)
    }

    fn loose_wire(&self) -> bool { self.drag.as_ref().is_some_and(|drag| drag.button.is_none()) }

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
    fn paint_order(&self) -> impl Iterator<Item = (usize, &Value)> {
        let items = self.visible_items();
        let front = items.clone().find(|(_, n)| id(n) == self.selected);
        items.filter(|(_, n)| id(n) != self.selected).chain(front)
    }

    fn node_at(&self, at: Pos) -> Option<(&Value, Option<bool>)> {
        self.paint_order().filter_map(|(_, node)| {
            let b = self.board.bounds(node);
            let socket = [true, false].into_iter().find(|&out| kind(node) != "folder" && near(port(b, out), at));
            (socket.is_some() || b.contains(&at)).then_some((node, socket))
        }).last()
    }

    pub(super) fn add_node(&mut self, kind: &str, cx: &mut Context<Self>) {
        // Prefer the next column. Wrap to a free row instead of piling cards up.
        let cols = (((self.board.rect.get().size.width.as_f32() / self.board.camera.scale) + 8.) / PITCH).floor().max(1.) as usize;
        let corner = self.board.camera.world(pos(36., 44.));
        let mut i = 0;
        let at = loop {
            let at = corner + pos((i % cols) as f32 * PITCH, (i / cols) as f32 * ROW);
            let candidate = Rect::new(at, size(px(WIDTH), px(HEIGHT)));
            if self.visible_items().all(|(_, node)| !overlaps(item_rect(node), candidate)) { break at; }
            i += 1;
        };
        self.insert_item(kind, at, None, cx);
    }

    pub(super) fn insert_item(&mut self, kind: &str, at: Pos, folder_name: Option<&str>, cx: &mut Context<Self>) {
        let key = uid();
        let mut add = json!({"op":"add", "id":key, "canvasId":self.board.canvas, "kind":kind, "x":at.x.as_f32(), "y":at.y.as_f32()});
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
    fn arrange_incoming<'a>(incoming: impl Iterator<Item = (usize, &'a Value)>, occupied: &mut Vec<Rect>, edits: &mut Vec<Value>) {
        let mut incoming = incoming.map(|(_, n)| (id(n), item_rect(n))).collect::<Vec<_>>();
        if incoming.iter().any(|(_, b)| occupied.iter().any(|&other| overlaps(*b, other))) {
            let left = incoming.iter().map(|(_, b)| b.left()).min().unwrap();
            let dx = occupied.iter().map(|b| b.right()).max().unwrap() + px(PITCH - WIDTH) - left;
            for (key, b) in &mut incoming {
                b.origin.x += dx;
                edits.push(move_to(key, b.origin));
            }
        }
        occupied.extend(incoming.into_iter().map(|(_, b)| b));
    }

    pub(super) fn place_items(&mut self, folder: &str, cx: &mut Context<Self>) {
        let mut edits = self.selected_ids().map(|id| json!({"op":"set","id":id,"folderId":folder})).collect::<Vec<_>>();
        let mut occupied = items(&self.data["project"], &self.board.canvas, folder).map(|(_, n)| item_rect(n)).collect();
        Self::arrange_incoming(self.visible_items().filter(|(_, n)| self.picked(id(n))), &mut occupied, &mut edits);
        self.node_edit(edits, cx);
    }

    pub(super) fn remove_node(&mut self, cx: &mut Context<Self>) {
        let mut edits = self.selected_ids().map(|id| json!({"op":"remove", "id":id})).collect::<Vec<_>>();
        if edits.is_empty() { return; }
        let mut occupied: Vec<_> = self.visible_items().filter(|(_, n)| !self.picked(id(n))).map(|(_, n)| item_rect(n)).collect();
        let remaining = occupied.len();
        for f in rows(&self.data["project"]["nodeFolders"]).iter().filter(|f| self.picked(id(f))) {
            Self::arrange_incoming(items(&self.data["project"], &self.board.canvas, id(f)), &mut occupied, &mut edits);
        }
        self.board.frame_all = occupied.len() > remaining;
        self.node_edit(edits, cx);
    }

    pub(super) fn fit_nodes(&mut self) {
        self.board.frame_all = false;
        let area = self.board.rect.get().size;
        let camera = Camera::fit(self.visible_items().map(|(_, n)| item_rect(n)), area, 36., ACTUAL_SIZE);
        self.board.camera = camera;
    }

    pub(super) fn focus_nodes(&mut self) {
        if self.selected.is_empty() && self.board.group.is_empty() { return; }
        let mut area = self.board.rect.get().size;
        let editing = self.node_list().any(|n| id(n) == self.selected);
        if editing { area.height -= editor_height(area.height) + px(20.); }
        let selected = self.visible_items().filter(|(_, n)| self.picked(id(n)));
        let camera = Camera::fit(selected.map(|(_, n)| self.board.placement(n, None)), area, 30., ACTUAL_SIZE * 1.65);
        self.board.frame_all = false;
        self.board.camera = camera;
    }

    // A scaled overview of the root folder. No previews, jobs or editor entities are opened.
    pub(in crate::creation) fn canvas_cover(&self, key: &str) -> (Div, String, String) {
        let project = &self.data["project"];
        let nodes = members(&project["nodes"], key).count();
        let folders = members(&project["nodeFolders"], key).count();
        let caption = format!("{nodes} 节点  ·  {folders} 文件夹");
        let p = self.palette;
        let preview = studio::media_well().h(px(110.)).flex_none();
        let root = items(project, key, "");
        let cards: BTreeMap<_, _> = root.clone().map(|(_, n)|
            (id(n), (item_rect(n), tone(n, p), kind(n) == "folder"))).collect();
        if cards.is_empty() {
            return (preview.child(studio::caption("空白画布", p)), caption.clone(), caption);
        }
        let mut lines = vec![];
        for (_, n) in root {
            for input in rows(&n["inputs"]) {
                if let Some(&(at, color, _)) = cards.get(label(input)) { lines.push((at, item_rect(n), color)); }
            }
        }
        let cards = cards.into_values().collect::<Vec<_>>();
        let overview = canvas(|_, _, _| (), move |bounds, _, window, _| {
            let bounds = style::projected_icon(bounds);
            let camera = Camera::fit(cards.iter().map(|c| c.0), bounds.size, 14., 0.28);
            let k = camera.scale;
            for (start, end, color) in lines {
                cable(bounds, port(camera.project(start), true), port(camera.project(end), false), color, false, k, window);
            }
            for (at, color, folder) in cards {
                let b = camera.project(at);
                let origin = bounds.origin + b.origin;
                window.paint_quad(gpui::fill(Bounds::new(origin, b.size), rgb(color).opacity(0.35)).corner_radii(px(16. * k)));
                let tab = size(b.size.width * if folder { 0.45 } else { 1. }, px(22. * k));
                window.paint_quad(gpui::fill(Bounds::new(origin, tab), rgb(color)).corner_radii(px(10. * k)));
            }
        }).size_full();
        (preview.child(overview), caption.clone(), caption)
    }

    pub(super) fn zoom_board(&mut self, factor: f32) {
        self.board.wheel.cancel();
        self.board.camera.zoom(self.board.center(), factor);
    }

    fn board_scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.prevent_default();
        cx.stop_propagation();
        if !self.enabled || self.board.drag.is_some() { return; }
        let d = event.delta.pixel_delta(window.line_height());
        if event.modifiers.shift || d.x.abs() > d.y.abs() {
            let delta = if d.x == px(0.) { d.y } else { d.x };
            let immediate = cx.reduce_motion() || self.palette == NativePalette::Contrast || crate::controls::precise_scroll(event);
            let x = &mut self.board.camera.pan.x;
            *x = px(self.board.wheel.wheel(x.as_f32(), delta.as_f32(), (f32::MIN, f32::MAX), immediate));
        } else {
            self.board.wheel.cancel();
            let at = event.position - self.board.rect.get().origin;
            self.board.camera.zoom(at, (d.y.as_f32() * 0.0026).exp());
        }
        cx.notify();
    }

    fn press_node(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        self.board.wheel.cancel();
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
            let b = self.board.bounds(n);
            let gesture = if let Some(grip) = Grip::CORNERS.into_iter().find(|g| g.hit(b).contains(&start)) {
                Gesture::Resize(grip)
            } else if let Some(output) = socket { Gesture::Wire { output } } else { Gesture::Move };
            if !matches!(gesture, Gesture::Move) || !self.board.group.contains(&key) { self.select_node(&key); }
            (key, gesture)
        } else { (String::new(), Gesture::Marquee) };
        if key.is_empty() { self.picker.retire(); }
        self.board.drag = Some(Drag { id: key, start, at: start, gesture, button: Some(e.button) });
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
                Gesture::Move | Gesture::Resize(_) if moved => {
                    self.board.landing = self.visible_items().filter(|(_, n)| self.picked(id(n)))
                        .map(|(_, n)| (id(n).to_owned(), self.board.placement(n, Some(&drag)))).collect();
                    let moves = self.board.landing.iter().map(|(key, b)| {
                        let mut edit = move_to(key, b.origin);
                        if matches!(drag.gesture, Gesture::Resize(_)) {
                            edit["width"] = json!(b.size.width.as_f32());
                            edit["height"] = json!(b.size.height.as_f32());
                        }
                        edit
                    }).collect::<Vec<_>>();
                    self.node_edit(moves, cx);
                }
                Gesture::Move => self.select_node(&drag.id),
                Gesture::Wire { .. } if drag.button.is_some() && near(drag.start, drag.at) => {
                    drag.button = None;
                    self.board.drag = Some(drag);
                }
                Gesture::Wire { output } => {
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

    pub(super) fn wiring(&self) -> Vec<(Pos, Pos, u32, bool)> {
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

    pub(super) fn node_board(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let x = &mut self.board.camera.pan.x;
        if let Some(next) = self.board.wheel.advance(x.as_f32(), false, window) { *x = px(next); }
        let p = self.palette;
        let owner = cx.weak_entity();
        let rect = self.board.rect.clone();
        let camera = self.board.camera;
        let lines = self.wiring();
        let surface = canvas(move |b, window, _| {
            if rect.replace(b).size != b.size { window.request_animation_frame(); }
        }, move |b, _, window, _| {
            grid(b, camera, p, window);
            for (a, end, color, active) in lines { cable(b, a, end, color, active, 1., window); }
            let panel = owner.clone();
            capture_pointer_for(window, move |cx| panel.upgrade()?.read(cx).board.drag.as_ref()?.button,
                move |input, at, cx| owner.update(cx, |this, cx| this.board_input(input, at, cx)).unwrap_or(false));
        }).absolute().inset_0().size_full();
        let focus = window.use_keyed_state("node-canvas-focus", cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
        let keys = focus.clone();
        let mut graph = div().id("node-canvas").relative().flex_1().min_w_0().min_h_0().overflow_hidden()
            .rounded(px(16.)).bg(gpui::rgba(if p == NativePalette::Contrast { 0x000000ff } else { 0x101216ad }))
            .track_focus(&focus).tab_stop(true).role(gpui::Role::Group).aria_label("节点画布")
            .capture_any_mouse_down(cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                if this.board.loose_wire() {
                    let input = if e.button == MouseButton::Left { SliderInput::Release(e.position.x) } else { SliderInput::Cancel };
                    this.board_input(input, e.position, cx);
                    cx.stop_propagation();
                    return;
                }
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
                if e.button == MouseButton::Left {
                    let at = e.position - this.board.rect.get().origin;
                    if let Some((node, None)) = this.node_at(at)
                        && kind(node) != "folder" && history_button(this.board.bounds(node)).is_some_and(|b| b.contains(&at)) {
                        return;
                    }
                }
                window.focus(&focus, cx);
                this.press_node(e, cx);
                cx.stop_propagation();
            })).on_mouse_down_out(cx.listener(|this, e: &MouseDownEvent, _, cx| {
                if this.board.loose_wire() { this.board_input(SliderInput::Cancel, e.position, cx); }
            })).on_scroll(cx.listener(Self::board_scroll))
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                let event = &pion_native_dev::shortcuts::local_event(event);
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
                    "f2" if !event.is_held => this.rename_selected(&keys, window, cx),
                    "f" if !event.is_held => this.focus_nodes(),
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
        let k = self.board.camera.scale.clamp(0.55, 1.25).min(b.size.height.as_f32() / 84.);
        let color = tone(n, p);
        let title = title(n, index);
        let element = ElementId::from(format!("node-card-{key}"));
        let button = style::selection_card(Button::new(element.clone()).cursor_pointer().accessibility_label(title.clone()), selected, p)
            .rounded(px(15. * k)).p(px(10. * k)).text_left();
        let card = style::selection_feedback(button, element.clone(), self.wire.scope().epoch, self.ready(), 15. * k, p, window, cx);
        let lift = style::displayed_lift(element.clone(), window, cx);
        let card = card.relative().child(crate::controls::selection_corners(element, selected, p));
        let head = div().flex().w_full().justify_between().items_center().gap_1().flex_none()
            .text_size(type_px(16.) * k).line_height(px(21. * k))
            .text_color(style::hover_ink(p, color, lift)).font_weight(FontWeight::SEMIBOLD)
            .child(div().min_w_0().truncate().child(title));
        let folder = kind(n) == "folder";
        let service = if folder { "文件夹" } else if n["assetId"].is_string() { "素材" }
            else { providers::title(label(&n["settings"]["provider"])) };
        let head = head.when(b.size.width >= px(166. * k), |d| d.child(div().text_size(type_px(13.) * k).text_color(style::hover_ink(p, p.colors().muted, lift)).child(service.to_owned())));
        let footer = b.size.height >= px(96.);
        let h = b.size.height.as_f32() - (if footer { 73. } else { 50. }) * k;
        let w = (b.size.width.as_f32() - 20. * k).max(1.);
        let preview = studio::media_well().h(px(h)).flex_none();
        let preview = if folder {
            let count = items(&self.data["project"], &self.board.canvas, key).count();
            preview.gap_1().child(crate::sidebar::entry_icon(true))
                .when(k >= 0.55, |d| d.text_size(type_px(15.) * k).child(format!("{count} 项")))
        } else if let Some(dots) = self.node_generation(key, cx) {
            preview.child(dots)
        } else if let Some(a) = asset && kind(n) == "video" && self.board.drag.is_none() && self.board.history.is_none() {
            let slot = Bounds::new(self.board.rect.get().origin + b.origin, b.size);
            preview.child(self.hover_thumb(a, slot, w, h, window, cx))
        } else if let Some(path) = asset.and_then(|a| a["thumbnail"].as_str()) {
            preview.child(self.thumb(path, w, h))
        } else if kind(n) == "audio" {
            let samples = asset.map(|a| rows(&a["waveform"])).unwrap_or_default();
            if samples.is_empty() { preview.text_color(rgb(color)).text_size(px(28. * k)).child("♪") }
            else { preview.px_2().child(assets::waveform(samples, color, h * 0.75)) }
        } else if k >= 0.5 { preview.child(studio::media_mark(kind(n) == "video", p)) } else { preview };
        let text = if folder { Some("双击打开") } else { asset.map(|a| label(&a["name"])) }
            .or_else(|| self.board.drafts.get(key).map(String::as_str))
            .unwrap_or_else(|| label(&n["prompt"])).lines().next().unwrap_or("待创作");
        let foot = div().w_full().min_w_0().truncate().text_size(type_px(14.) * k).line_height(px(19. * k)).child(text.to_owned());
        let target = key.to_owned();
        let card = card.text_color(style::hover_ink(p, p.colors().text, lift))
            .child(head).child(preview).when(footer, |d| d.child(foot.pr(px(16.))))
            .on_click(cx.listener(move |this, event, _, cx| {
                if this.ready() && matches!(event, ClickEvent::Keyboard(_) | ClickEvent::Touch(_)) {
                    if folder { this.visit_folder(&target); } else { this.select_node(&target); }
                    cx.notify();
                }
            })).with_images();
        let mut box_ = div().absolute().left(b.left()).top(b.top()).w(b.size.width).h(b.size.height).child(card);
        for grip in Grip::CORNERS {
            let hit = grip.hit(b);
            let cursor = if grip.left == grip.top { gpui::CursorStyle::ResizeUpLeftDownRight }
                else { gpui::CursorStyle::ResizeUpRightDownLeft };
            box_ = box_.child(div().absolute().left(hit.left() - b.left()).top(hit.top() - b.top())
                .size(hit.size.width).cursor(cursor)
                .when(!grip.left && !grip.top && footer, |d| d.text_size(type_px(13.)).line_height(px(16.))
                    .text_color(style::hover_ink(p, p.colors().muted, lift)).child("◢")));
        }
        if folder { return box_; }
        if let Some(rect) = history_button(b) {
            let node = key.to_owned();
            let button = style::action_on(None, format!("history-{key}"), "历史".to_owned(), self.ready(),
                self.wire.scope().epoch, p, window, cx).w_full().h_full().px_1().text_size(type_px(14.))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_node(&node);
                    this.open_node_history(window, cx);
                    cx.stop_propagation();
                }));
            box_ = box_.child(div().absolute().left(rect.left() - b.left()).top(rect.top() - b.top()).w(rect.size.width).h(rect.size.height).child(button));
        }
        for output in [false, true] {
            let pin = port(b, output) - b.origin;
            let id = ElementId::from(format!("node-port-{output}-{key}"));
            let socket = div().id(id.clone()).absolute().left(pin.x - px(8.)).top(pin.y - px(8.)).size(px(16.))
                .cursor(gpui::CursorStyle::Crosshair).rounded_full().flex().items_center().justify_center();
            let (socket, lift) = style::feedback(socket, id, self.wire.scope().epoch, self.ready(), p, window, cx);
            let ink = style::hover_ink(p, color, lift);
            let socket = socket.when(p != NativePalette::Contrast, |d| style::floating(d, 8., lift, cx).absolute())
                .border_2().border_color(ink)
                .when(output, |d| d.child(div().rounded_full().size(px(7.)).bg(ink)));
            box_ = box_.child(style::Projected(socket).with_images());
        }
        box_
    }
}

fn history_button(b: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
    (b.size.width >= px(148.) && b.size.height >= px(112.)).then(||
        Bounds::new(point(b.right() - px(78.), b.top() + px(32.)), size(px(58.), px(30.))))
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

fn cable(b: Bounds<Pixels>, a: Pos, end: Pos, color: u32, active: bool, k: f32, window: &mut Window) {
    let bend = ((end.x - a.x).abs() * 0.45).clamp(px(36. * k), px(180. * k));
    if a.x.min(end.x) - bend > b.size.width || a.x.max(end.x) + bend < px(0.)
        || a.y.min(end.y) > b.size.height || a.y.max(end.y) < px(0.) { return; }
    let arm = point(bend, px(0.));
    let (a, end) = (b.origin + a, b.origin + end);
    let mut line = PathBuilder::stroke(px(if active { 2.8 } else { (2. * k).max(1.) }));
    line.move_to(a);
    if end.x <= a.x && (end.y - a.y).abs() < px(HEIGHT * 0.6 * k) {
        // Loop back through the gutter rather than crossing both media wells.
        let inset = point(px(56. * k), px(0.));
        let y = a.y.max(end.y) + px(HEIGHT * 0.62 * k);
        let (right, left) = (point(a.x, y), point(end.x, y));
        line.cubic_bezier_to(right, a + inset, right + inset);
        line.line_to(left);
        line.cubic_bezier_to(end, left - inset, end - inset);
    } else { line.cubic_bezier_to(end, a + arm, end - arm); }
    line.move_to(end - pos(18. * k, 5. * k));
    line.line_to(end - pos(11. * k, 0.));
    line.line_to(end - pos(18. * k, -5. * k));
    let mut ink = rgb(color);
    if !active { ink.a = 0.75; }
    if let Ok(path) = line.build() { window.paint_path(path, ink); }
}
