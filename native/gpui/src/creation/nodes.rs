//! A project canvas. Nodes, folders and ordered connections are project edits;
//! the camera, selection and in-progress gestures belong to this window.
use super::*;
use gpui::{Bounds, Pixels, Point, canvas, point};
use studio::{find, id, kind, uid};
use std::collections::BTreeSet;

mod board;
mod history;
mod inspector;
mod manager;
mod menu;
pub(super) use manager::CanvasEdit;
#[cfg(test)] mod tests;

const MEDIA: [(&str, &str); 3] = [("image", "＋ 图像"), ("video", "＋ 视频"), ("audio", "＋ 音频")];

// Reserve room for the prompt and model row while keeping the card accessible on short canvases.
fn editor_height(height: Pixels) -> Pixels { (height * 0.48).min(px(260.)) }

struct View {
    camera: board::Camera,
    folder: String,
    selection: BTreeSet<String>,
}

#[derive(Default)]
pub(super) struct Board {
    project: String,
    pub(super) canvas: String,
    views: BTreeMap<String, View>,
    opening: Option<String>,
    rect: Rc<Cell<Bounds<Pixels>>>,
    camera: board::Camera,
    wheel: pion_native_dev::scroll::WheelAxis,
    drag: Option<board::Drag>,
    menu: Option<menu::Menu>,
    history: Option<history::History>,
    landing: BTreeMap<String, Bounds<Pixels>>,
    folder: String,
    group: BTreeSet<String>,
    frame_all: bool,
    editor_scroll: ScrollHandle,
    drafts: BTreeMap<String, String>,
    saving: bool,
    failed: bool,
    pending_generation: Option<String>,
}

impl Board {
    fn attach(&mut self, project: &Value) {
        if self.project != id(project) {
            *self = Self { project: id(project).to_owned(), canvas: first_canvas(project).to_owned(),
                frame_all: true, ..Default::default() };
        }
    }

    pub(super) fn cancel(&mut self) {
        self.wheel.cancel();
        self.pending_generation = None;
        self.drag = None;
        self.menu = None;
        self.history = None;
    }

    pub(super) fn clear_selection(&mut self) {
        self.cancel();
        self.group.clear();
    }

    fn reconcile(&mut self, project: &Value, selected: &str) -> Option<BTreeSet<String>> {
        if !self.folder.is_empty() && find(&project["nodeFolders"], &self.folder).is_none() {
            self.folder.clear();
            self.frame_all = true;
        }
        if selected.is_empty() && self.group.is_empty() { return None; }
        let keys: BTreeSet<_> = items(project, &self.canvas, &self.folder).map(|(_, n)| id(n))
            .filter(|&key| key == selected || self.group.contains(key)).map(str::to_owned).collect();
        (keys.len() != self.group.len() + usize::from(!selected.is_empty())).then_some(keys)
    }

    pub(super) fn has_edits(&self) -> bool { !self.drafts.is_empty() }
    pub(super) fn waiting_for_save(&self) -> bool { self.has_edits() && !self.failed }

    // Called after the main request slot clears. A normal edit receipt has already
    // advanced the text baseline. Keep rejected text for an explicit retry.
    pub(super) fn save_failed(&mut self) -> bool {
        if !std::mem::take(&mut self.saving) { return false; }
        self.landing.clear();
        self.opening = None;
        self.pending_generation = None;
        self.failed = self.has_edits();
        true
    }
}

fn title(node: &Value, index: usize) -> String {
    node["name"].as_str().map(str::to_owned)
        .unwrap_or_else(|| format!("{:02}  {}", index + 1, images::media_title(kind(node))))
}

// Legacy items have no canvasId. Number nodes within their canvas, across all its folders.
fn canvas_of(item: &Value) -> &str { item["canvasId"].as_str().unwrap_or("default") }
fn first_canvas(project: &Value) -> &str {
    rows(&project["nodeCanvases"]).first().map(id).unwrap_or("default")
}

fn members<'a>(list: &'a Value, canvas: &'a str) -> impl Iterator<Item = &'a Value> + Clone {
    rows(list).iter().filter(move |item| canvas_of(item) == canvas)
}

fn items<'a>(project: &'a Value, canvas: &'a str, folder: &'a str) -> impl Iterator<Item = (usize, &'a Value)> + Clone {
    members(&project["nodes"], canvas).enumerate().chain(members(&project["nodeFolders"], canvas).enumerate())
        .filter(move |(_, n)| label(&n["folderId"]) == folder)
}

impl CreationPanel {
    fn node_list(&self) -> impl Iterator<Item = &Value> + Clone {
        members(&self.data["project"]["nodes"], &self.board.canvas)
    }

    fn visible_items(&self) -> impl Iterator<Item = (usize, &Value)> + Clone {
        items(&self.data["project"], &self.board.canvas, &self.board.folder)
    }

    fn picked(&self, key: &str) -> bool { self.selected == key || self.board.group.contains(key) }

    fn selected_ids(&self) -> impl Iterator<Item = &str> {
        self.board.group.iter().map(String::as_str).chain((!self.selected.is_empty()).then_some(self.selected.as_str()))
    }

    fn select_items(&mut self, mut keys: BTreeSet<String>) {
        let single = if keys.len() == 1 { keys.pop_first() } else { None };
        self.select_node(single.as_deref().unwrap_or_default());
        self.board.group = keys;
    }

    fn select_node(&mut self, key: &str) {
        self.board.group.clear();
        self.picker.retire();
        if self.selected != key {
            self.board.pending_generation = None;
            self.board.history = None;
            self.selected = key.to_owned();
            self.board.editor_scroll.set_offset(Default::default());
            self.form["nodeOption"] = Value::Null;
        }
    }

    fn switch_canvas(&mut self, key: &str) {
        if key == self.board.canvas { return; }
        self.board.cancel();
        let view = View { camera: self.board.camera, folder: std::mem::take(&mut self.board.folder),
            selection: self.selected_ids().map(str::to_owned).collect() };
        self.board.views.insert(std::mem::replace(&mut self.board.canvas, key.to_owned()), view);
        let saved = self.board.views.remove(key);
        self.board.frame_all = saved.is_none();
        self.board.editor_scroll.set_offset(Default::default());
        self.form["nodeOption"] = Value::Null;
        if let Some(saved) = saved {
            self.board.camera = saved.camera;
            self.board.folder = saved.folder;
            self.select_items(saved.selection);
        } else {
            self.board.camera = board::Camera::default();
            self.select_node("");
        }
    }

    pub(super) fn choose_canvas(&mut self, key: &str, cx: &mut Context<Self>) {
        self.switch_canvas(key);
        if let Some(keys) = self.board.reconcile(&self.data["project"], &self.selected) { self.select_items(keys); }
        if self.board.waiting_for_save() { self.flush_properties(cx); }
        cx.notify();
    }

    pub(super) fn locate_node(&mut self, key: &str, cx: &mut Context<Self>) {
        self.show_jobs(false);
        if self.page != CreationPage::Nodes { self.show(CreationPage::Nodes, cx); }
        self.board.attach(&self.data["project"]);
        let Some(node) = find(&self.data["project"]["nodes"], key) else { return };
        let target = canvas_of(node).to_owned();
        let folder = label(&node["folderId"]).to_owned();
        self.switch_canvas(&target);
        self.board.folder = folder;
        self.select_node(key);
        self.board.frame_all = true;
    }

    pub(super) fn node_prompt_changed(&mut self, key: &str, cx: &App) {
        if self.page != CreationPage::Nodes { return; }
        let text = self.value(&format!("node:{key}"), cx);
        self.board.drafts.insert(key.to_owned(), text);
        self.board.failed = false;
    }

    pub(super) fn accept_nodes(&mut self, op: &str, project: &Value) {
        if self.page != CreationPage::Nodes || !project.is_object() { return; }
        let nodes = &project["nodes"];
        if self.data["project"]["nodeCanvases"] != project["nodeCanvases"] { self.video.stop(); }
        self.board.attach(project);
        if let Some(history) = &mut self.board.history {
            history.refresh(&self.data["project"], project, &self.selected);
        }
        if op == "nodes.edit" {
            if let Some(key) = self.board.opening.take() { self.switch_canvas(&key); }
            self.board.saving = false;
            self.board.failed = false;
            self.board.landing.clear();
        }
        self.board.drag = None;
        self.board.drafts.retain(|key, text| find(nodes, key).is_some_and(|n| n["prompt"] != text.as_str()));
        if self.board.drafts.is_empty() { self.board.failed = false; }
        self.bodies.retain(|key, _| key.strip_prefix("node:").is_none_or(|key| {
            self.board.drafts.contains_key(key) || find(nodes, key).is_some_and(|next|
                find(&self.data["project"]["nodes"], key).is_some_and(|old| old["prompt"] == next["prompt"])
                    || op == "nodes.edit")
        }));
        if find(&project["nodeCanvases"], &self.board.canvas).is_none() {
            self.switch_canvas(first_canvas(project));
        }
        if let Some(keys) = self.board.reconcile(project, &self.selected) {
            self.close_node_menu();
            self.select_items(keys);
        }
    }

    // An edit made just after typing includes that text, even before the debounce.
    // Change events supply committed text; never read a marked range into a request.
    fn node_edit(&mut self, edit: impl IntoIterator<Item = Value>, cx: &mut Context<Self>) {
        if self.page != CreationPage::Nodes || !self.ready() { return; }
        let nodes = &self.data["project"]["nodes"];
        self.board.drafts.retain(|key, text| find(nodes, key).is_some_and(|n| n["prompt"] != text.as_str()));
        let mut edits: Vec<_> = self.board.drafts.iter().map(|(id, prompt)| json!({"op":"set","id":id,"prompt":prompt})).collect();
        edits.extend(edit);
        self.board.failed = false;
        if edits.is_empty() { return; }
        self.board.saving = true;
        self.send("nodes.edit", json!({"edits":edits}), cx);
    }

    pub(super) fn flush_nodes(&mut self, cx: &mut Context<Self>) -> bool {
        if self.board.failed || self.board.drag.is_some() { return true; }
        if self.board.has_edits() { self.node_edit(None, cx); }
        if self.board.saving { return true; }
        if let Some(key) = self.board.pending_generation.take()
            && let Some(node) = find(&self.data["project"]["nodes"], &key) {
            if kind(node) == "audio" {
                self.send("generate.prepare", json!({"nodeId":key}), cx);
            } else {
                self.send("generate.confirm", json!({"nodeId":key,"provider":node["settings"]["provider"]}), cx);
            }
            return true;
        }
        false
    }

    pub(super) fn node_settings(&mut self, cx: &mut Context<Self>, apply: impl FnOnce(&mut Value)) {
        let Some(node) = find(&self.data["project"]["nodes"], &self.selected) else { return };
        let mut settings = node["settings"].clone();
        apply(&mut settings);
        if settings != node["settings"] {
            self.form["nodeOption"] = Value::Null;
            self.node_edit(Some(json!({"op":"set", "id":self.selected, "settings":settings})), cx);
        }
    }

    pub(super) fn nodes_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.board.attach(&self.data["project"]);
        if self.board.frame_all && !self.board.saving && self.board.rect.get().size.width > px(0.) { self.fit_nodes(); }
        let p = self.palette;
        let name = find(&self.data["project"]["nodeCanvases"], &self.board.canvas)
            .map_or("画布 1", |item| label(&item["name"])).to_owned();
        let mut tools = style::actions().gap_1().child(self.catalog_selector(&name, window, cx));
        for (kind, name) in MEDIA {
            tools = tools.child(self.action(format!("node-add-{kind}"), name, window, cx,
                move |this, cx| this.add_node(kind, cx)));
        }
        tools = tools.child(self.asset_import(window, cx));
        let percent = format!("{:.0}%", self.board.camera.scale / board::ACTUAL_SIZE * 100.);
        let zoom = style::actions().gap_1()
            .child(self.action("node-out", "−", window, cx, |this, _| this.zoom_board(0.8)).accessibility_label("缩小画布"))
            .child(self.action("node-scale", &percent, window, cx, |this, _| this.zoom_board(board::ACTUAL_SIZE / this.board.camera.scale))
                .accessibility_label("还原画布比例"))
            .child(self.action("node-in", "＋", window, cx, |this, _| this.zoom_board(1.25)).accessibility_label("放大画布"))
            .child(self.action("node-fit", "适配", window, cx, |this, _| this.fit_nodes()))
            .child(self.action("node-focus", "聚焦 · F", window, cx, |this, _| this.focus_nodes())
                .when(self.selected.is_empty() && self.board.group.is_empty(), |b| style::Projected(b.0.disabled(true))));
        if self.board.failed {
            tools = tools.child(self.action("node-retry", "重试保存", window, cx, |this, cx| this.node_edit(None, cx)));
        }
        let bar = style::actions().justify_between().flex_none().child(tools).child(zoom);
        let path = self.node_path(window, cx);
        let popup = self.node_popup(window, cx).or_else(|| self.history_panel(window, cx));
        // The editor is a sibling: its controls own their hits before the canvas capture handler.
        let desk = div().relative().flex().w_full().min_w_0().flex_grow(1.).flex_shrink_0()
            .h(px(368.)).overflow_hidden().child(self.node_board(window, cx))
            .when(popup.is_none() && !self.video.browsing(), |d| d.children(self.node_editor(window, cx)));
        div().w_full().min_w_0().flex().flex_col().flex_grow(1.).flex_shrink_0().gap_2().text_color(rgb(p.colors().text))
            .child(bar).children(path).child(desk).children(popup)
    }
}
