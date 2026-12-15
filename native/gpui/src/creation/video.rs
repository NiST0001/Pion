//! Native video desk. The monitor and timeline use the same sequence frame.
use super::*;
use std::time::Instant;

mod edit;
mod inspector;
mod layout;
mod monitor;
mod playback;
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
    desk_width: Rc<Cell<Option<f32>>>,
    positions: BTreeMap<String, position::Project>,
    zoom: i32,
    scale: bool,
    snap: bool,
    format: bool,
    drag: Option<timeline::Drag>,
    timeline: ScrollHandle,
    lanes: Option<timeline::LaneViewport>,
    originals: BTreeMap<String, String>,
}

impl VideoState {
    pub(super) fn stop(&mut self) {
        self.playing = None;
        self.playback.stop();
        self.scrub = None;
        self.desk.cancel();
        self.drag = None;
        self.preview_revision = None;
    }

    fn seek(&mut self, frame: i64) {
        self.stop();
        self.cursor = frame.max(0);
        self.playback.request_still(self.cursor);
    }

    fn switch(&mut self, sequence: &str) -> String {
        self.stop();
        self.format = false;
        self.switcher.clear();
        self.lanes = None;
        std::mem::replace(&mut self.sequence, sequence.to_owned())
    }
}

fn pane(p: NativePalette, cx: &App) -> Div {
    style::settings_surface(p, cx).gap(px(6.)).p(px(9.))
}

fn pane_scroll(id: impl Into<ElementId>) -> gpui::Stateful<Div> {
    div().id(id).flex().flex_col().flex_1().min_h_0().overflow_y_scroll()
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
        self.video.stop();
        self.send("sequences.save", json!({"sequence":seq}), cx);
    }

    fn video_edit(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Value) -> Result<(), String>) {
        let Some(mut seq) = self.sequence().cloned() else { return };
        match edit(&mut seq) {
            Ok(()) => self.video_save(seq, cx),
            Err(error) => self.error = Some(error),
        }
    }

    fn track_edit(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Value) -> Result<(), String>) {
        let key = self.video.track.clone();
        self.video_edit(cx, |seq| {
            let t = list(seq, "tracks").iter_mut().find(|t| id(t) == key).ok_or("请选择轨道")?;
            edit(t)
        });
    }

    fn add_track(&mut self, k: &str, cx: &mut Context<Self>) {
        let Some(mut seq) = self.sequence().cloned() else { return };
        let mode = inspector::AUDIO_MODES.iter().find(|(key, _)| *key == k);
        let mut track = new_track(if mode.is_some() { "aiAudio" } else { k }, self.video.cursor, seconds_to_frames(&seq, 15.));
        if let Some((mode, name)) = mode {
            track["mode"] = json!(mode);
            track["name"] = json!(format!("AI {name}"));
        }
        self.video.track = id(&track).to_owned();
        self.video.desk.timeline = None;
        list(&mut seq, "tracks").push(track);
        self.video_save(seq, cx);
    }

    fn place_asset(&mut self, cx: &mut Context<Self>) {
        let Some(mut seq) = self.sequence().cloned() else { return };
        let Some(asset) = find(&self.data["project"]["assets"], &self.video.asset) else { return };
        self.video.track = insert_asset(&mut seq, &self.video.track, asset, self.video.cursor);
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
        let mut actions = style::actions().gap_1().child(self.action("video-import", "导入素材", window, cx,
            |this, cx| this.show(CreationPage::Assets, cx)));
        if let Some(asset) = find(assets, &self.video.asset) {
            actions = actions.child(self.action("video-place", "插入片段", window, cx, Self::place_asset));
            let target = find(&seq["tracks"], &self.video.track).filter(|t| t["locked"] != true);
            if target.is_some_and(|t| matches!((kind(t), kind(asset)), ("aiAudio", "audio") | ("aiVideo", "video"))
                && t["selectedId"] != asset["id"]) {
                let source = asset["id"].clone();
                actions = actions.child(self.action("video-import-version", "用作当前轨版本", window, cx,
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
        let library = pane_scroll("video-library").track_scroll(&self.video.desk.library)
            .child(crate::controls::RowBand::new(rows(assets).len(), 62., 4., move |visible, _, window, cx| {
                owner.update(cx, |view, cx| {
                    let assets = rows(&view.data["project"]["assets"]);
                    assets[visible].iter().map(|asset| view.video_asset_card(asset, window, cx)).collect()
                }).unwrap_or_default()
            }));
        let count = rows(assets).len();
        pane(p, cx).child(style::actions().justify_between().child(studio::heading("素材"))
            .child(studio::caption(&format!("{count} 项"), p)))
            .child(actions.flex_none())
            .when(count == 0, |panel| panel.child(studio::caption("从素材库导入图片、视频或音频。", p)))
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
                .child(div().truncate().text_size(px(16.)).text_color(rgb(if selected { p.selection_ink() } else { p.colors().text }))
                    .when(selected, |d| d.child("✓ ")).child(name))
                .child(div().truncate().text_size(px(14.)).text_color(rgb(p.colors().muted)).child(detail)));
        let card = self.video_asset_source(card, asset, cx);
        style::selection_feedback(card, button_id, self.wire.scope().epoch, enabled, 15., p, window, cx)
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.ready() { this.video.asset = key.clone(); cx.notify(); }
            })).with_images().into_any_element()
    }

    fn video_header(&mut self, seq: Option<&Value>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let mut header = div().w_full().min_w_0().flex().flex_col().gap_3();
        if let Some(seq) = seq {
            let choices = rows(&self.data["project"]["sequences"]).iter().map(|s| style::PickerChoice {
                value: id(s).to_owned(), label: label(&s["name"]).to_owned(),
            }).collect();
            let picker = self.studio_picker("video-sequences", label(&seq["name"]), choices, window, cx, |this, key| {
                this.selected = key;
                this.sync_video_position();
            });
            let film = style::actions().min_w_0().gap_1()
                .child(div().min_w_0().max_w_full().w(px(174.)).child(picker))
                .child(self.action("video-new-sequence", if self.video.format { "取消新建" } else { "＋ 短片" },
                    window, cx, |this, _| {
                        this.video.format = !this.video.format;
                        if this.video.format { this.video.stop(); }
                    }).accessibility_label(if self.video.format { "取消新建" } else { "新建短片" }));
            header = header.child(style::actions().justify_between().child(film)
                .when(!self.video.format, |d| d.child(self.tool_tabs(seq, window, cx)).child(self.desk_controls(window, cx))));
        }
        if self.video.format || seq.is_none() {
            let mut form = style::settings_surface(p, cx).max_w(px(704.)).self_center().gap_4()
                .when(seq.is_none(), |d| d.mt(px(32.)))
                .child(style::actions().gap_4().child(studio::media_mark(true, p))
                    .child(studio::heading("新建短片").text_size(px(23.))))
                .child(self.field("movie-name", "短片名", "新短片", window, cx));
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
                .child(studio::primary(self.action("video-create", "创建短片", window, cx, |this, cx| {
                    let mut movie = json!({"id":uid(), "name":this.value("movie-name", cx), "tracks":[], "updatedAt":chrono::Utc::now().timestamp_millis()});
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

    pub(super) fn video_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.sync_video_position();
        if !self.enabled || !self.wire.scope().active || !window.is_visible() || !window.is_window_active() {
            self.video.stop();
        } else if self.wire.busy() {
            // A pending still request keeps its preview revision.
            self.video.playing = None;
            self.video.playback.stop();
            self.video.scrub = None;
            self.video.desk.cancel();
            self.video.drag = None;
        }
        let sequence = self.sequence().cloned();
        let mut root = div().relative().w_full().min_w_0().flex().flex_col().flex_grow(1.).flex_shrink_0().gap_2().text_size(px(16.))
            .child(self.video_header(sequence.as_ref(), window, cx));
        let Some(seq) = sequence.filter(|_| !self.video.format) else { self.video.stop(); return root };
        if self.ready() && find(&seq["tracks"], &self.video.track).is_none() {
            self.video.track = rows(&seq["tracks"]).first().map(id).unwrap_or_default().to_owned();
        }
        let previous = self.video.cursor;
        self.advance_storyboard(&seq, window, cx);
        // Advance the monitor first; all controls read its playhead in this frame.
        // The inspector still edits saved values during a trim preview.
        let preview = self.video.drag.as_ref().and_then(|drag| drag.preview(&seq, &self.video));
        let displayed = preview.as_ref().unwrap_or(&seq);
        let monitor = self.video_monitor(displayed, window, cx);
        if previous != self.video.cursor { self.video.reveal_cursor(fps(displayed)); }
        let inspector = self.video.desk.inspector_visible().then(|| self.video_inspector(&seq, window, cx));
        let tool = self.tool_panel(displayed, window, cx);
        let (desk, below) = self.video_desk(displayed, monitor, inspector, tool, window, cx);
        root = root.child(desk)
            .child(self.video_timeline(preview.unwrap_or(seq), window, cx))
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && (this.video.desk.cancel() || this.video.scrub.take().is_some()) {
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        root.children(below).child(self.video_gestures(cx))
    }
}
