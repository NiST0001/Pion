//! Browse delivered takes without changing the node's output or starting a generation.
use super::*;
use crate::controls::primary_activation;
use gpui::{AnyElement, FocusHandle, KeyDownEvent, MouseDownEvent, ObjectFit, ScrollStrategy, StyledImage,
    UniformListScrollHandle, img, uniform_list};

#[derive(Clone, Copy)]
struct Take {
    asset: usize,
    job: Option<usize>,
    created: Option<i64>,
}

// A job can deliver several results. Preserve the provider's order within each batch.
fn takes(project: &Value, node: &str) -> Vec<Take> {
    let library = rows(&project["assets"]);
    let assets: BTreeMap<_, _> = library.iter().enumerate().map(|(i, a)| (id(a), i)).collect();
    let mut results = Vec::new();
    for (i, job) in rows(&project["jobs"]).iter().enumerate().rev() {
        if job["nodeId"] != node || job["status"] != "done" { continue; }
        let mut push = |asset| results.push(Take { asset, job: Some(i), created: job["createdAt"].as_i64() });
        if let Some(ids) = job["outputIds"].as_array() {
            for key in ids { if let Some(&index) = assets.get(label(key)) { push(index); } }
        } else if let Some(key) = job["outputId"].as_str() {
            if let Some(&index) = assets.get(key) { push(index); }
        } else {
            for (index, _) in library.iter().enumerate().filter(|(_, a)| a["jobId"] == job["id"]) { push(index); }
        }
    }
    if let Some(n) = find(&project["nodes"], node) {
        for entry in rows(&n["audioOutputs"]).iter().rev() {
            if let Some(&asset) = assets.get(label(&entry["assetId"])) {
                results.push(Take { asset, job: None, created: entry["createdAt"].as_i64() });
            }
        }
    }
    results.sort_by_key(|take| std::cmp::Reverse(take.created));
    results
}

#[test]
fn history_merges_only_delivered_takes_and_local_renders_for_the_same_node() {
    let project = json!({
        "nodes":[{"id":"a","assetId":"import","audioOutputs":[{"assetId":"render","createdAt":3}]}],
        "assets":[{"id":"import"},{"id":"render"},{"id":"old","jobId":"legacy"},{"id":"new"}],
        "jobs":[{"id":"legacy","nodeId":"a","status":"done","createdAt":1},
            {"id":"attached","nodeId":"a","status":"done","createdAt":4,"outputId":"new"},
            {"id":"other","nodeId":"b","status":"done","createdAt":5,"outputId":"import"},
            {"id":"pending","nodeId":"a","status":"submitted","outputId":"import"}]
    });
    assert_eq!(takes(&project, "a").iter().map(|t| (t.asset, t.job)).collect::<Vec<_>>(),
        [(3, Some(1)), (1, None), (2, Some(0))]);
}

pub(super) struct History {
    focus: FocusHandle,
    previous: Option<FocusHandle>,
    takes: Vec<Take>,
    index: usize,
    list: UniformListScrollHandle,
    details: ScrollHandle,
    player: video::ResultPlayer,
    error: Option<String>,
}

impl History {
    fn choose(&mut self, index: usize) {
        if index == self.index || index >= self.takes.len() { return; }
        self.player.stop();
        self.error = None;
        self.index = index;
        self.list.scroll_to_item(index, ScrollStrategy::Nearest);
        self.details.set_offset(Default::default());
    }

    pub(super) fn refresh(&mut self, old: &Value, project: &Value, node: &str) {
        let current = self.takes.get(self.index).map(|t| &old["assets"][t.asset]);
        self.takes = takes(project, node);
        let keep = current.and_then(|a| self.takes.iter().position(|t| {
            let new = &project["assets"][t.asset];
            id(new) == id(a) && new["path"] == a["path"]
        }));
        if keep.is_none() { self.player.stop(); self.error = None; }
        self.index = keep.unwrap_or_default();
        if !self.takes.is_empty() { self.list.scroll_to_item(self.index, ScrollStrategy::Nearest); }
    }
}

impl CreationPanel {
    pub(super) fn open_node_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form["deleteHistory"] = Value::Null;
        self.picker.retire();
        let focus = cx.focus_handle();
        let previous = window.focused(cx);
        window.focus(&focus, cx);
        self.board.history = Some(History {
            focus, previous, takes: takes(&self.data["project"], &self.selected), index: 0,
            list: Default::default(), details: Default::default(), player: Default::default(), error: None,
        });
        cx.notify();
    }

    fn close_node_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(history) = self.board.history.take() && let Some(previous) = history.previous {
            window.focus(&previous, cx);
        }
        cx.notify();
    }

    fn history_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.prefer_character_input || event.keystroke.modifiers.modified() { return; }
        let Some(h) = &mut self.board.history else { return };
        match event.keystroke.key.as_str() {
            "escape" => self.close_node_history(window, cx),
            "up" | "left" => h.choose(h.index.saturating_sub(1)),
            "down" | "right" => h.choose(h.index + 1),
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    fn history_row(&self, index: usize, layer: &Option<studio::Surface>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let history = self.board.history.as_ref().unwrap();
        let take = history.takes[index];
        let asset = &self.data["project"]["assets"][take.asset];
        let name = label(&asset["name"]).to_owned();
        let date = take.created.and_then(chrono::DateTime::from_timestamp_millis)
            .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
        let p = self.palette;
        let selected = index == history.index;
        let key = ElementId::from(format!("node-take-{}", id(asset)));
        let card = style::selection_card(Button::new(key.clone()).cursor_pointer().focus_visible(|s| s.underline())
            .accessibility_label(format!("{date} {name}")), selected, p)
            .relative().p_2().flex_row().items_center().gap_2().text_left();
        let (card, lift) = style::feedback(card, key, self.wire.scope().epoch, true, p, window, cx);
        let ink = style::hover_ink(p, if selected { p.selection_ink() } else { p.colors().text }, lift);
        let thumb = if kind(asset) == "audio" {
            studio::media_well().w(px(62.)).h(px(48.)).flex_none().child(assets::waveform(rows(&asset["waveform"]), p.colors().muted, 34.))
        } else { self.thumb(label(&asset["thumbnail"]), 62., 48.) };
        let target = id(asset).to_owned();
        let card = self.asset_source(card, asset, cx);
        let card = style::Projected(card.children(layer.as_ref().map(|face| face(15., lift))))
            .child(thumb).child(div().flex().flex_col().flex_1().min_w_0().text_size(type_px(16.)).text_color(ink)
                .child(div().truncate().child(name)).child(studio::caption(&date, p).truncate()))
            .on_click(cx.listener(move |this, event, _, cx| {
                if primary_activation(event) && let Some(h) = &mut this.board.history
                    && h.takes.get(index).is_some_and(|t| id(&this.data["project"]["assets"][t.asset]) == target) {
                    h.choose(index);
                    cx.stop_propagation();
                    cx.notify();
                }
            })).with_images();
        div().w_full().h(px(74.)).pb(px(6.)).child(card).into_any_element()
    }

    pub(super) fn history_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let history = self.board.history.as_ref()?;
        let p = self.palette;
        let viewport = window.viewport_size();
        let count = history.takes.len();
        let (w, h) = if count == 0 { (392., 116.) } else { (960., 688.) };
        let width = (viewport.width - px(32.)).clamp(px(1.), px(w));
        let height = (viewport.height - px(48.)).clamp(px(1.), px(h));
        let wide = width >= px(680.);
        let current = history.takes.get(history.index).copied();
        let (panel, option) = studio::floating("node-history", p, window, cx);
        let title = if count == 0 { "节点历史".to_owned() } else { format!("节点历史 · {} / {count}", history.index + 1) };
        let close = self.floating_action("node-history-close", "关闭", true, &option, window, cx)
            .on_click(cx.listener(|this, _, window, cx| this.close_node_history(window, cx)));
        let mut body = panel.w(width).h(height).role(gpui::Role::Dialog).aria_label(title.clone()).track_focus(&history.focus)
            .child(style::actions().flex_none().justify_between().child(studio::heading(&title)).child(close))
            .capture_key_down(cx.listener(Self::history_key))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                this.close_node_history(window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }));
        if let Some(take) = current {
            let owner = cx.weak_entity();
            let layer = option.clone();
            let list = uniform_list("node-take-list", count, move |range, window, cx| {
                owner.update(cx, |this, cx| range.map(|i| this.history_row(i, &layer, window, cx)).collect()).unwrap_or_default()
            }).track_scroll(&history.list).flex_none().when_else(wide, |d| d.w(px(258.)).h_full(),
                |d| d.w_full().h(px(148.).min(height * 0.25)));
            let wheel = pion_native_dev::scroll::SmoothScrollHandle::retained("node-take-list",
                Some(&history.list.0.borrow().base_handle), false, window, cx);
            let mut details = video::pane_scroll("node-take-detail", window, cx, Some(&history.details)).min_w_0().gap_2();
            let project = &self.data["project"];
            let asset = &project["assets"][take.asset];
            let path = self.original_path(asset);
            let h = (height.as_f32() * if wide { 0.56 } else { 0.33 }).max(92.);
            let mut actions = style::actions().flex_none();
            if kind(asset) == "image" {
                details = details.child(self.image_preview(asset, path.as_deref(), "原图", Some(h)).flex_none());
            } else {
                let history = self.board.history.as_mut().unwrap();
                let frame = path.as_deref().and_then(|path| history.player.result_frame(asset, path, &mut history.error, window, cx));
                let mut well = studio::media_well().h(px(h)).flex_none();
                if let Some(frame) = frame { well = well.child(img(frame).size_full().object_fit(ObjectFit::Contain)); }
                else if kind(asset) == "audio" {
                    well = well.child(assets::waveform(rows(&asset["waveform"]), p.colors().muted, h * 0.7));
                } else if let Some(path) = asset["thumbnail"].as_str() {
                    well = well.child(img(std::path::Path::new(path)).size_full().object_fit(ObjectFit::Contain));
                } else { well = well.child(studio::media_mark(true, p)); }
                details = details.child(well).child(label(&asset["name"]).to_owned())
                    .child(studio::caption(&assets::media_info(asset), p));
                if let Some(error) = &history.error { details = details.child(error.clone()); }
                let title = if history.player.playing() { "停止" } else { "播放" };
                actions = actions.child(self.floating_action("node-history-play", title, path.is_some(), &option, window, cx)
                    .on_click(cx.listener(|this, event, _, cx| {
                        if primary_activation(event) && let Some(h) = &mut this.board.history {
                            h.error = None;
                            h.player.toggle_result();
                            cx.notify();
                        }
                    })));
            }
            if let Some(i) = take.job {
                let job = &project["jobs"][i];
                let job_id = job["id"].clone();
                let prompt = label(&job["input"]["prompt"]);
                details = details.child(studio::caption(&images::requested(job), p).flex_none().whitespace_normal())
                    .when(!prompt.is_empty(), |d| d.child(div().flex_none().whitespace_normal().child(prompt.to_owned())));
                actions = actions.child(self.project_button("node-history-job", "查看任务", &option, window, cx, move |this, window, cx| {
                    this.close_node_history(window, cx);
                    this.show_jobs(true);
                    this.form["nodeJob"] = job_id.clone();
                }));
            }
            let args = json!({"nodeId":self.selected,"assetId":asset["id"],"revision":project["revision"],
                "id":take.job.map(|i| &project["jobs"][i]["id"])});
            let confirm = self.form["deleteHistory"] == args;
            let title = if confirm { "确认永久删除此结果和文件" } else { "删除此结果…" };
            actions = actions.child(self.project_button("node-history-delete", title, &option, window, cx, move |this, _, cx| {
                if confirm {
                    this.form["deleteHistory"] = Value::Null;
                    if let Some(history) = &mut this.board.history { history.player.stop(); }
                    this.send("history.delete", args.clone(), cx);
                } else { this.form["deleteHistory"] = args.clone(); }
            }));
            if confirm {
                actions = actions.child(self.project_button("node-history-cancel", "取消", &option, window, cx,
                    |this, _, _| this.form["deleteHistory"] = Value::Null));
            }
            let target = asset["id"].clone();
            if self.data["nodeOutputs"][&self.selected] == target {
                actions = actions.child(studio::caption("当前输出", p));
            } else {
                actions = actions.child(self.project_button("node-history-pin", "设为输出", &option, window, cx, move |this, window, cx| {
                    this.close_node_history(window, cx);
                    this.node_edit(Some(json!({"op":"set","id":this.selected,"assetId":target})), cx);
                }));
            }
            body = body.child(div().flex().flex_1().min_h_0().gap_3().when(!wide, |d| d.flex_col())
                .child(details).child(list).child(wheel.wheel_listener(false, |_| None)))
                .child(actions.justify_end());
        } else {
            body = body.child(studio::caption("这个节点还没有生成结果。", p));
        }
        Some(motion::popup(body, point((viewport.width - width) / 2., (viewport.height - height) / 2.), p, window, cx))
    }
}
