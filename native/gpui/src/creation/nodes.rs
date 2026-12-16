//! A project canvas. Only placements, ordered connections and node settings are edits;
//! the camera, selection and in-progress gestures belong to this window.
use super::*;
use gpui::{Bounds, Pixels, Point, canvas, point};
use studio::{find, id, kind, uid};

mod board;
mod inspector;
#[cfg(test)] mod tests;

#[derive(Default)]
pub(super) struct Board {
    project: String,
    width: Rc<Cell<Option<f32>>>,
    rect: Rc<Cell<Bounds<Pixels>>>,
    camera: board::Camera,
    drag: Option<board::Drag>,
    landing: Option<(String, Point<Pixels>)>,
    frame_all: bool,
    inspector: ScrollHandle,
    drafts: BTreeMap<String, String>,
    saving: bool,
    failed: bool,
    audio: Option<String>,
}

impl Board {
    pub(super) fn cancel(&mut self) { self.drag = None; }
    pub(super) fn has_edits(&self) -> bool { !self.drafts.is_empty() }
    pub(super) fn waiting_for_save(&self) -> bool { self.has_edits() && !self.failed }

    // Called after the main request slot clears. A normal edit receipt has already
    // advanced the text baseline. Keep rejected text for an explicit retry.
    pub(super) fn save_failed(&mut self) -> bool {
        if !std::mem::take(&mut self.saving) { return false; }
        self.landing = None;
        self.audio = None;
        self.failed = self.has_edits();
        true
    }
}

fn title(node: &Value, index: usize) -> String {
    format!("{:02}  {}", index + 1, images::media_title(kind(node)))
}

impl CreationPanel {
    fn node_list(&self) -> &[Value] { rows(&self.data["project"]["nodes"]) }

    fn select_node(&mut self, key: &str) {
        if self.selected != key {
            self.picker.retire();
            self.selected = key.to_owned();
            self.board.inspector.set_offset(Default::default());
        }
    }

    pub(super) fn locate_node(&mut self, key: &str, cx: &mut Context<Self>) {
        self.show_jobs(false);
        if self.page != CreationPage::Nodes { self.show(CreationPage::Nodes, cx); }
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
            self.board.landing = None;
        }
        self.board.cancel();
        self.board.drafts.retain(|key, text| find(nodes, key).is_some_and(|n| n["prompt"] != text.as_str()));
        if self.board.drafts.is_empty() { self.board.failed = false; }
        self.bodies.retain(|key, _| key.strip_prefix("node:").is_none_or(|key| {
            self.board.drafts.contains_key(key) || find(nodes, key).is_some_and(|next|
                find(&self.data["project"]["nodes"], key).is_some_and(|old| old["prompt"] == next["prompt"])
                    || op == "nodes.edit")
        }));
        if find(nodes, &self.selected).is_none() { self.select_node(""); }
    }

    // An edit made just after typing includes that text, even before the debounce.
    // Change events supply committed text; never read a marked range into a request.
    fn node_edit(&mut self, edit: Option<Value>, cx: &mut Context<Self>) {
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
            self.node_edit(Some(json!({"op":"set", "id":self.selected, "settings":settings})), cx);
        }
    }

    fn remove_node(&mut self, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            self.node_edit(Some(json!({"op":"remove", "id":self.selected})), cx);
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
        for (kind, name) in [("image", "＋ 图像"), ("video", "＋ 视频"), ("audio", "＋ 音频")] {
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
        let measured = self.board.width.clone();
        let narrow = measured.get().unwrap_or(window.viewport_size().width.as_f32() - 24.) < 740.;
        let measure = canvas(move |bounds, window, _| {
            let width = bounds.size.width.as_f32();
            if measured.replace(Some(width)) != Some(width) { window.request_animation_frame(); }
        }, |_, _, _, _| ()).absolute().inset_0();
        let graph = self.node_board(window, cx);
        let inspector = self.node_inspector(window, cx).flex_none()
            .when_else(narrow, |d| d.w_full().h(px(385.)), |d| d.w(px(312.)).h_full());
        let desk = div().relative().flex().gap_3().w_full().min_w_0().flex_grow(1.).flex_shrink_0()
            .h(px(if narrow { 765. } else { 368. })).when(narrow, |d| d.flex_col())
            .child(measure).child(graph).child(inspector);
        div().w_full().min_w_0().flex().flex_col().flex_grow(1.).flex_shrink_0().gap_2().text_color(rgb(p.colors().text))
            .capture_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" && this.dismiss_review_key(window, cx) { cx.stop_propagation(); }
            }))
            .child(bar).child(desk).children(self.review_panel(window, cx))
    }
}
