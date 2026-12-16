//! A project canvas. Nodes, folders and ordered connections are project edits;
//! the camera, selection and in-progress gestures belong to this window.
use super::*;
use gpui::{Bounds, Pixels, Point, canvas, point};
use studio::{find, id, kind, uid};
use std::collections::BTreeSet;

mod board;
mod inspector;
mod menu;
#[cfg(test)] mod tests;

const MEDIA: [(&str, &str); 3] = [("image", "＋ 图像"), ("video", "＋ 视频"), ("audio", "＋ 音频")];

#[derive(Default)]
pub(super) struct Board {
    project: String,
    rect: Rc<Cell<Bounds<Pixels>>>,
    camera: board::Camera,
    drag: Option<board::Drag>,
    menu: Option<menu::Menu>,
    landing: BTreeMap<String, Point<Pixels>>,
    folder: String,
    group: BTreeSet<String>,
    frame_all: bool,
    editor_scroll: ScrollHandle,
    drafts: BTreeMap<String, String>,
    saving: bool,
    failed: bool,
    audio: Option<String>,
}

impl Board {
    pub(super) fn cancel(&mut self) {
        self.drag = None;
        self.menu = None;
    }

    pub(super) fn clear_selection(&mut self) {
        self.cancel();
        self.group.clear();
    }

    pub(super) fn has_edits(&self) -> bool { !self.drafts.is_empty() }
    pub(super) fn waiting_for_save(&self) -> bool { self.has_edits() && !self.failed }

    // Called after the main request slot clears. A normal edit receipt has already
    // advanced the text baseline. Keep rejected text for an explicit retry.
    pub(super) fn save_failed(&mut self) -> bool {
        if !std::mem::take(&mut self.saving) { return false; }
        self.landing.clear();
        self.audio = None;
        self.failed = self.has_edits();
        true
    }
}

fn title(node: &Value, index: usize) -> String {
    node["name"].as_str().map(str::to_owned)
        .unwrap_or_else(|| format!("{:02}  {}", index + 1, images::media_title(kind(node))))
}

// Connections and jobs use the whole project. Only the canvas is scoped to a folder.
fn items<'a>(project: &'a Value, folder: &'a str) -> impl DoubleEndedIterator<Item = (usize, &'a Value)> + Clone {
    rows(&project["nodes"]).iter().enumerate().chain(rows(&project["nodeFolders"]).iter().enumerate())
        .filter(move |(_, n)| label(&n["folderId"]) == folder)
}

impl CreationPanel {
    fn node_list(&self) -> &[Value] { rows(&self.data["project"]["nodes"]) }

    fn visible_items(&self) -> impl DoubleEndedIterator<Item = (usize, &Value)> + Clone {
        items(&self.data["project"], &self.board.folder)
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
            self.selected = key.to_owned();
            self.board.editor_scroll.set_offset(Default::default());
            self.form["nodeOption"] = Value::Null;
        }
    }

    pub(super) fn locate_node(&mut self, key: &str, cx: &mut Context<Self>) {
        self.show_jobs(false);
        if self.page != CreationPage::Nodes { self.show(CreationPage::Nodes, cx); }
        if let Some(node) = find(&self.data["project"]["nodes"], key) {
            self.board.folder = label(&node["folderId"]).to_owned();
        }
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
        if self.board.project != id(project) {
            self.board = Board { project: id(project).to_owned(), frame_all: true, ..Default::default() };
        }
        if op == "nodes.edit" {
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
        if !self.board.folder.is_empty() && find(&project["nodeFolders"], &self.board.folder).is_none() {
            self.board.folder.clear();
            self.board.frame_all = true;
        }
        let keys = items(project, &self.board.folder).map(|(_, n)| id(n)).filter(|key| self.picked(key))
            .map(str::to_owned).collect::<BTreeSet<_>>();
        if keys.len() != self.selected_ids().count() {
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
        if let Some(node) = self.board.audio.take() && self.selected == node {
            self.send("generate.prepare", json!({"nodeId":node}), cx);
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
        let project = id(&self.data["project"]);
        if project != self.board.project {
            self.board = Board { project: project.to_owned(), frame_all: true, ..Default::default() };
        }
        if self.board.frame_all && !self.board.saving && self.board.rect.get().size.width > px(0.) { self.fit_nodes(); }
        let p = self.palette;
        let mut tools = style::actions().gap_1();
        for (kind, name) in MEDIA {
            tools = tools.child(self.action(format!("node-add-{kind}"), name, window, cx,
                move |this, cx| this.add_node(kind, cx)));
        }
        tools = tools.child(self.asset_import(window, cx));
        let percent = format!("{:.0}%", self.board.camera.scale * 100.);
        let zoom = style::actions().gap_1()
            .child(self.action("node-out", "−", window, cx, |this, _| this.zoom_board(0.8)).accessibility_label("缩小画布"))
            .child(self.action("node-scale", &percent, window, cx, |this, _| this.zoom_board(1. / this.board.camera.scale))
                .accessibility_label("还原画布比例"))
            .child(self.action("node-in", "＋", window, cx, |this, _| this.zoom_board(1.25)).accessibility_label("放大画布"))
            .child(self.action("node-fit", "适配", window, cx, |this, _| this.fit_nodes()));
        if self.board.failed {
            tools = tools.child(self.action("node-retry", "重试保存", window, cx, |this, cx| this.node_edit(None, cx)));
        }
        let bar = style::actions().justify_between().flex_none().child(tools).child(zoom);
        let path = self.node_path(window, cx);
        let review = self.review_panel(window, cx);
        let popup = self.node_popup(window, cx);
        // The editor is a sibling: its controls own their hits before the canvas capture handler.
        let desk = div().relative().flex().w_full().min_w_0().flex_grow(1.).flex_shrink_0()
            .h(px(368.)).overflow_hidden().child(self.node_board(window, cx))
            .when(popup.is_none(), |d| d.children(self.node_editor(review.is_some(), window, cx)));
        div().w_full().min_w_0().flex().flex_col().flex_grow(1.).flex_shrink_0().gap_2().text_color(rgb(p.colors().text))
            .capture_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" && this.dismiss_review_key(window, cx) { cx.stop_propagation(); }
            }))
            .child(bar).children(path).child(desk).children(review).children(popup)
    }
}
