//! Native video desk. The monitor and timeline use the same sequence frame.
use pion_native_dev::scroll::SmoothViewport;
use super::*;
use std::time::Instant;

mod catalog;
mod edit;
mod inspector;
mod layout;
mod monitor;
mod playback;
mod review;
mod position;
mod timeline;
mod captions;
mod exchange;
mod bus;
mod recording;
mod compositions;
mod compare;
mod reference;
mod export;
mod models;
mod analysis;
#[cfg(test)] mod tests;
use edit::*;
use studio::{find, id, kind, uid};
pub(super) use models::{model_details, model_title};
pub(super) use playback::Playback as ResultPlayer;

#[derive(Default)]
pub(super) struct VideoState {
    project: String,
    sequence: String,
    track: String,
    asset: String,
    cursor: i64,
    playing: Option<(Instant, i64)>,
    playback: playback::Playback,
    program_rail: Option<(i64, crate::controls::slider::Rail)>,
    scrub: Option<gpui::Bounds<gpui::Pixels>>,
    switcher: String,
    preview_revision: Option<u64>,
    desk: layout::Desk,
    positions: BTreeMap<String, position::Project>,
    zoom: i32,
    scale: bool,
    snap: bool,
    format: bool,
    drag: Option<timeline::Drag>,
    pub(super) pending_drop: Option<Value>,
    menu: Option<timeline::Menu>,
    review: Option<review::Review>,
    inspector_bounds: Rc<Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    catalog: Option<catalog::Catalog>,
    timeline: ScrollHandle,
    pan_wheel: pion_native_dev::scroll::WheelAxis,
    track_wheel: pion_native_dev::scroll::WheelAxis,
    lanes: Option<timeline::LaneViewport>,
    originals: BTreeMap<String, String>,
    save: inspector::Autosave,
}

impl VideoState {
    pub(super) fn stop(&mut self) {
        self.menu = None;
        self.catalog = None;
        self.review = None;
        self.stop_motion();
    }

    fn stop_motion(&mut self) {
        self.playing = None;
        self.playback.stop();
        self.scrub = None;
        self.pan_wheel.cancel();
        self.track_wheel.cancel();
        self.desk.cancel();
        self.drag = None;
        self.preview_revision = None;
    }

    fn seek(&mut self, frame: i64) {
        self.stop();
        self.cursor = frame.max(0);
        self.playback.request_still(self.cursor);
    }

    pub(super) fn asset_folder(&self) -> String { format!("video:{}", self.sequence) }

    fn switch(&mut self, sequence: &str) -> String {
        self.stop();
        self.format = false;
        self.switcher.clear();
        self.lanes = None;
        std::mem::replace(&mut self.sequence, sequence.to_owned())
    }
}

pub(super) fn generation<'a>(seq: &'a Value, key: &str) -> Option<(&'a Value, &'a Value)> {
    let lane = owner(seq, key)?;
    Some((lane, find(&lane["generations"], key)?))
}

fn pane(p: NativePalette, cx: &App) -> Div {
    style::settings_surface(p, cx).gap(px(6.)).p(px(9.))
}

pub(super) fn pane_scroll(id: impl Into<ElementId>, window: &mut Window, cx: &mut gpui::App, handle: Option<&ScrollHandle>) -> gpui::Stateful<Div> {
    div().id(id).flex().flex_col().flex_1().min_h_0().smooth_y(window, cx, handle)
        .on_scroll(|_, _, cx| cx.stop_propagation())
}

impl CreationPanel {
    fn live_field(&mut self, key: &str, title: &str, initial: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        use gpui_base::input::InputEvent;
        let fresh = !self.fields.contains_key(key);
        let field = self.field(key, title, initial, window, cx);
        if fresh {
            cx.subscribe(&self.fields[key], |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) { cx.notify(); }
            }).detach();
        }
        field
    }

    fn sequence(&self) -> Option<&Value> {
        find(&self.data["project"]["sequences"], &self.video.sequence)
    }

    fn video_save(&mut self, seq: Value, cx: &mut Context<Self>) {
        self.video.menu = None;
        self.video.catalog = None;
        self.video.stop_motion();
        self.send("sequences.save", json!({"sequence":seq}), cx);
    }

    fn video_edit(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Value) -> Result<(), String>) {
        let Some(mut seq) = self.sequence().cloned() else { return };
        match edit(&mut seq) {
            Ok(()) => self.video_save(seq, cx),
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn track_edit(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Value) -> Result<(), String>) {
        let key = self.video.track.clone();
        self.video_edit(cx, |seq| {
            let t = subject_mut(seq, &key).ok_or("请选择轨道")?;
            edit(t)
        });
    }

    fn add_track(&mut self, k: &str, cx: &mut Context<Self>) {
        let Some(mut seq) = self.sequence().cloned() else { return };
        let lane = new_track(k, self.video.cursor, 0);
        self.video.track = id(&lane).to_owned();
        self.clear_clip_selection();
        list(&mut seq, "tracks").push(lane);
        self.video.desk.timeline = None;
        self.video_save(seq, cx);
    }

    fn add_generation(&mut self, k: &str, cx: &mut Context<Self>) {
        let Some(mut seq) = self.sequence().cloned() else { return };
        let mode = inspector::AUDIO_MODES.iter().find(|(key, _)| *key == k);
        let mut block = new_track(if mode.is_some() { "aiAudio" } else { "aiVideo" },
            self.video.cursor, seconds_to_frames(&seq, 15.));
        if let Some((mode, name)) = mode {
            block["mode"] = json!(mode);
            block["name"] = json!(format!("AI {name}"));
        }
        self.video.track = insert_generation(&mut seq, &self.video.track, block);
        if let Some(g) = subject(&seq, &self.video.track) { self.video.cursor = start(g); }
        self.clear_clip_selection();
        self.video.desk.timeline = None;
        self.video_save(seq, cx);
    }

    fn place_asset(&mut self, cx: &mut Context<Self>) {
        let Some(mut seq) = self.sequence().cloned() else { return };
        let Some(asset) = find(&self.data["project"]["assets"], &self.video.asset) else { return };
        (self.video.track, self.video.cursor) = insert_asset(&mut seq, &self.video.track, asset, self.video.cursor);
        self.clear_clip_selection();
        self.video_save(seq, cx);
    }

    fn add_marker(&mut self, group: &'static str, cut: bool, cx: &mut Context<Self>) {
        let position = self.video.cursor;
        let asset = self.video.asset.clone();
        self.track_edit(cx, |track| {
            let at = position - start(track);
            if cut { put_marker(track, "shots", at, "")?; }
            put_marker(track, group, at, &asset)
        });
    }

    fn video_library(&self, seq: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let assets = &self.data["project"]["assets"];
        let mut actions = self.asset_import(window, cx).gap_1();
        if let Some(asset) = find(assets, &self.video.asset) {
            actions = actions.child(self.action("video-place", "插入片段", window, cx, Self::place_asset));
            let target = owner(seq, &self.video.track).filter(|t| t["locked"] != true)
                .and_then(|t| generation_at(t, self.video.cursor));
            if target.is_some_and(|t| matches!((kind(t), kind(asset)), ("aiAudio", "audio") | ("aiVideo", "video"))
                && t["selectedId"] != asset["id"]) {
                let source = asset["id"].clone();
                actions = actions.child(self.action("video-import-version", "用作当前片段版本", window, cx,
                    move |this, cx| this.timeline_command("version.select", json!({"assetId":source}), cx)));
            }
            if kind(asset) == "image" && target.is_some_and(|t| kind(t) == "aiVideo") {
                actions = actions.child(self.action("video-frame", "放入本镜头", window, cx,
                    |this, cx| this.add_marker("frames", false, cx)))
                    .child(self.action("video-cut-frame", "切镜并放图", window, cx,
                        |this, cx| this.add_marker("frames", true, cx)));
            }
        }
        let owner = cx.weak_entity();
        let items: Vec<_> = self.page_assets().map(|(i, _)| i).collect();
        let count = items.len();
        let library = pane_scroll("video-library", window, cx, Some(&self.video.desk.library))
            .child(crate::controls::RowBand::new(count, 62., 4., move |visible, _, window, cx| {
                owner.update(cx, |view, cx| {
                    let assets = rows(&view.data["project"]["assets"]);
                    items[visible].iter().map(|&i| view.video_asset_card(&assets[i], window, cx)).collect()
                }).unwrap_or_default()
            }));
        pane(p, cx).child(style::actions().justify_between().child(studio::heading("素材"))
            .child(studio::caption(&format!("{count} 项"), p)))
            .child(actions.flex_none())
            .when(count == 0, |panel| panel.child(studio::caption("可直接导入，或从素材库链接到本视频。", p)))
            .child(library)
    }

    fn video_asset_card(&self, asset: &Value, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = self.palette;
        let key = id(asset).to_owned();
        let selected = key == self.video.asset;
        let name = label(&asset["name"]).to_owned();
        let preview = label(&asset["thumbnail"]);
        let enabled = self.ready();
        let button_id = ElementId::from(format!("video-asset-{key}"));
        let mut detail = track_name(kind(asset)).to_owned();
        if let Some(s) = asset["duration"].as_f64() { detail.push_str(&format!(" · {s:.2} s")); }
        if frame(&asset["audioStreams"]) > 0 { detail.push_str(" · 有声"); }
        let card = style::selection_card(Button::new(button_id.clone()).disabled(!enabled)
            .when(enabled, |b| b.cursor_pointer()).accessibility_label(name.clone())
            .focus_visible(|s| s.underline()), selected, p)
            .flex_row().h(px(62.)).flex_none().gap_2().items_center().p_2()
            .when(!preview.is_empty(), |b| b.child(self.thumb(preview, 60., 43.)))
            .child(div().flex_1().min_w_0().flex().flex_col().text_left()
                .child(div().truncate().text_size(type_px(16.)).text_color(rgb(p.colors().text)).child(name))
                .child(div().truncate().text_size(type_px(14.)).text_color(rgb(p.colors().muted)).child(detail)));
        let card = self.asset_source(card, asset, cx);
        let card = self.video_asset_source(card, asset, cx);
        self.asset_feedback(card, button_id, selected, window, cx)
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.ready() { this.video.asset = key.clone(); cx.notify(); }
            })).with_images().into_any_element()
    }

    fn video_header(&mut self, seq: Option<&Value>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let mut header = div().w_full().min_w_0().flex().flex_col().gap_3();
        if let Some(seq) = seq {
            let film = style::actions().min_w_0().gap_1()
                .child(self.catalog_selector(label(&seq["name"]), window, cx))
                .child(self.action("video-new-sequence", if self.video.format { "取消新建" } else { "＋ 视频" },
                    window, cx, |this, _| {
                        this.video.format = !this.video.format;
                        if this.video.format { this.video.stop(); }
                    }).accessibility_label(if self.video.format { "取消新建" } else { "新建视频" }));
            header = header.child(style::actions().justify_between().child(film)
                .when(!self.video.format, |d| d.child(self.tool_tabs(seq, window, cx)).child(self.desk_controls(window, cx))));
        }
        if self.video.format || seq.is_none() {
            let mut form = style::settings_surface(p, cx).max_w(px(704.)).self_center().gap_4()
                .when(seq.is_none(), |d| d.mt(px(32.)))
                .child(style::actions().gap_4().child(studio::media_mark(true, p))
                    .child(studio::heading("新建视频").text_size(type_px(23.))))
                .child(self.field("movie-name", "视频名称", "新视频", window, cx));
            for group in [[("width", "宽度 · px", "1920"), ("height", "高度 · px", "1080")],
                [("fps", "帧率分子", "30"), ("fpsDen", "帧率分母", "1")]] {
                let mut pair = style::actions().gap_3();
                for (key, title, initial) in group {
                    pair = pair.child(self.field(&format!("movie-{key}"), title, initial, window, cx)
                        .w(px(130.)).flex_grow(1.));
                }
                form = form.child(pair);
            }
            let footer = style::actions().items_end().justify_between()
                .child(self.field("movie-sampleRate", "音频采样率 · Hz", "48000", window, cx).w(px(180.)))
                .child(studio::primary(self.action("video-create", "创建视频", window, cx, |this, cx| {
                    let mut movie = json!({"id":uid(), "name":this.value("movie-name", cx), "updatedAt":chrono::Utc::now().timestamp_millis()});
                    for key in ["width", "height", "fps", "fpsDen", "sampleRate"] {
                        let Some(n) = this.value(&format!("movie-{key}"), cx).trim().parse::<u32>().ok().filter(|n| *n > 0) else {
                            this.error = Some("请填写正整数尺寸、帧率和采样率".into());
                            return;
                        };
                        movie[key] = json!(n);
                    }
                    this.selected = id(&movie).to_owned();
                    this.video_save(movie, cx);
                }), p));
            header = header.child(form.child(footer));
        }
        header
    }

    // Keep the released frame visible without changing the editable project snapshot.
    fn pending_drop(&self) -> Option<&Value> {
        let args = self.wire.pending_args("timeline.edit")?;
        let project = &self.data["project"];
        self.video.pending_drop.as_ref().filter(|seq| args["projectId"] == project["id"]
            && args["revision"] == project["revision"] && args["sequenceId"] == self.video.sequence
            && seq["id"] == args["sequenceId"])
    }

    pub(super) fn video_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.sync_video_position();
        if !self.ready() { self.video.menu = None; self.video.catalog = None; }
        // The window owner already revokes input on blur, hide or navigation.
        // Do not cancel an accepted transport click on the redraw that launches it.
        if !self.enabled || !self.wire.scope().active {
            self.video.stop_motion();
        } else if !self.transport_ready() {
            // A pending still request keeps its preview revision.
            self.video.playing = None;
            // Play can flush the final keystroke. Start with the acknowledged recipe.
            if !(self.saving_properties() && self.video.playback.needs_source() && self.video.playback.playing()) {
                self.video.playback.stop();
            }
            self.video.scrub = None;
            self.video.desk.cancel();
            self.video.drag = None;
        }
        let sequence = self.pending_drop().or_else(|| self.sequence()).cloned();
        let mut root = div().relative().w_full().min_w_0().flex().flex_col().flex_grow(1.).flex_shrink_0().text_size(type_px(16.))
            .child(self.video_header(sequence.as_ref(), window, cx).mb_2());
        let Some(seq) = sequence.filter(|_| !self.video.format) else { self.video.stop_motion(); return root };

        let previous = self.video.cursor;
        self.advance_storyboard(&seq, window, cx);
        // Advance the monitor first; all controls read its playhead in this frame.
        // During an edit the previous revision can still be missing the selected cut.
        if self.video.drag.is_none() && !self.wire.busy()
            && let Some(lane) = owner(&seq, &self.video.track).or_else(|| rows(&seq["tracks"]).first()) {
            let target = self.picked_block(lane).map(|c| if ai(c) { c } else { lane })
                .or_else(|| generation_at(lane, self.video.cursor)).unwrap_or(lane);
            if self.video.track != id(target) { self.video.track = id(target).to_owned(); }
        }
        let preview = self.video.drag.as_ref().and_then(|drag| drag.preview(&seq, &self.video));
        let displayed = preview.as_ref().unwrap_or(&seq);
        let monitor = self.video_monitor(displayed, window, cx);
        if previous != self.video.cursor { self.video.reveal_cursor(fps(displayed)); }
        let inspector = self.video.desk.inspector_visible().then(|| {
            let slot = self.video.inspector_bounds.clone();
            let measure = gpui::canvas(move |bounds, window, _| {
                slot.set(Some(bounds.intersect(&window.content_mask().bounds)));
            }, |_, _, _, _| ()).absolute().inset_0().size_full();
            self.video_inspector(&seq, window, cx).relative().child(measure)
        });
        let tool = self.tool_panel(displayed, window, cx);
        let (desk, below, heights) = self.video_desk(displayed, monitor, inspector, tool, window, cx);
        root = root.child(desk).child(self.timeline_divider(window, cx))
            .child(self.video_timeline(preview.unwrap_or(seq), heights, window, cx))
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && this.dismiss_review_key(window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                } else if event.keystroke.key == "escape" && (this.video.desk.cancel() || this.video.scrub.take().is_some()) {
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        root.children(below.map(|panel| panel.mt_2())).child(self.video_gestures(cx)).children(self.review_panel(window, cx))
    }
}
