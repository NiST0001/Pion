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
    style::raised(div().flex().flex_col().gap_2().p_2().min_w_0(), p, p.colors().raised, 13., cx)
        .when(p == NativePalette::Contrast, |d| d.border_1().border_color(rgb(p.colors().border)))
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
        let mut actions = style::actions().child(self.action("video-import", "导入素材", window, cx,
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
        let library = div().id("video-library").flex().flex_col().flex_1().min_h_0().overflow_y_scroll()
            .track_scroll(&self.video.desk.library)
            .child(crate::controls::RowBand::new(rows(assets).len(), 62., 4., move |visible, _, window, cx| {
                owner.update(cx, |view, cx| {
                    let assets = rows(&view.data["project"]["assets"]);
                    assets[visible].iter().map(|asset| view.video_asset_card(asset, window, cx)).collect()
                }).unwrap_or_default()
            }));
        pane(p, cx).child(actions).child(library)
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
        let mut choices = style::actions();
        for item in rows(&self.data["project"]["sequences"]) {
            let key = id(item).to_owned();
            let current = key == self.video.sequence;
            choices = choices.child(self.action(format!("video-seq-{key}"), label(&item["name"]), window, cx, move |this, _| {
                this.selected = key.clone();
                this.sync_video_position();
            }).selected(current));
        }
        let mut header = div().flex().flex_col().gap_2();
        if seq.is_some() {
            header = header.child(choices.child(self.action("video-new-sequence", if self.video.format { "取消新建" } else { "＋ 新建短片" },
                window, cx, |this, _| this.video.format = !this.video.format)));
        }
        if self.video.format || seq.is_none() {
            let mut form = style::actions().items_end();
            for (key, title, initial) in [("name", "短片名", "新短片"), ("width", "宽", "1920"), ("height", "高", "1080"),
                ("fps", "帧率分子", "30"), ("fpsDen", "帧率分母", "1"), ("sampleRate", "采样率", "48000")] {
                form = form.child(self.field(&format!("movie-{key}"), title, initial, window, cx)
                    .w(px(if key == "name" { 185. } else { 108. })));
            }
            header = header.child(form.child(self.action("video-create", "创建", window, cx, |this, cx| {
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
            })));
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
            self.video.desk.cancel();
            self.video.drag = None;
        }
        let sequence = self.sequence().cloned();
        let mut root = div().relative().w_full().min_w_0().flex().flex_col().gap_3().text_size(px(16.))
            .child(self.video_header(sequence.as_ref(), window, cx));
        let Some(seq) = sequence else { self.video.stop(); return root };
        if self.ready() && find(&seq["tracks"], &self.video.track).is_none() {
            self.video.track = rows(&seq["tracks"]).first().map(id).unwrap_or_default().to_owned();
        }
        self.advance_storyboard(&seq, window, cx);
        // Advance the monitor first; all controls read its playhead in this frame.
        // The inspector still edits saved values during a trim preview.
        let preview = self.video.drag.as_ref().and_then(|drag| drag.preview(&seq, &self.video));
        let displayed = preview.as_ref().unwrap_or(&seq);
        let monitor = self.video_monitor(displayed, window, cx);
        let inspector = self.video.desk.inspector_visible().then(|| self.video_inspector(&seq, window, cx));
        let captions = self.captions(displayed, window, cx);
        let exchange = self.exchange_controls(displayed, window, cx);
        let analysis = self.analysis_controls(displayed, window, cx);
        let compositions = self.composition_controls(displayed, window, cx);
        let recording = self.recording_controls(displayed, window, cx);
        let bus = self.bus_controls(displayed, window, cx);
        let export = self.export_controls(displayed, window, cx);
        let transfer = json!({"sequenceIds":[id(&seq)]});
        root = root.child(self.video_desk(displayed, monitor, inspector, window, cx))
            .child(self.video_timeline(preview.unwrap_or(seq), window, cx))
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && this.video.desk.cancel() {
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        root.child(analysis).child(compositions).child(captions).child(recording).child(bus).child(export).child(exchange).child(self.transfer_row(transfer, window, cx))
            .child(self.jobs_view(window, cx)).child(self.video_gestures(cx))
    }
}
