//! Playback and scrubbing share the current composition. A cached movie is optional.
use super::*;
use crate::controls::StatusHint;
use gpui::{ObjectFit, StyledImage, img, retain_all};
use std::path::Path;

mod transform;
mod transport;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Controls { Range, Preview }

// Both marks name visible frames. The out point stays on screen for a full frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Interval {
    pub(super) first: i64,
    pub(super) last: i64,
}

#[derive(Clone, Copy)]
pub(super) enum Mark { In, Out, Loop, Clear }

impl Interval {
    pub(super) fn read(marks: &Value, length: i64) -> Self {
        let end = (length - 1).max(0);
        let first = frame(&marks["in"]).min(end);
        Self { first, last: marks["out"].as_i64().unwrap_or(end).clamp(first, end) }
    }

    fn edit(marks: &mut Value, action: Mark, cursor: i64, length: i64) {
        let at = cursor.min((length - 1).max(0));
        let old = Self::read(marks, length);
        match action {
            Mark::In => {
                marks["in"] = json!(at);
                if at > old.last { marks["out"] = Value::Null; }
            }
            Mark::Out => {
                marks["out"] = json!(at);
                if at < old.first { marks["in"] = Value::Null; }
            }
            Mark::Loop => marks["loop"] = json!(marks["loop"] != true),
            Mark::Clear => *marks = Value::Null,
        }
    }

    fn wrap(self, at: i64) -> i64 {
        self.first + (at - self.first).rem_euclid(self.last - self.first + 1)
    }
}

fn generating_at(seq: &Value, key: &str, frame: i64) -> bool {
    generation(seq, key).is_some_and(|(lane, clip)| {
        let flag = if audio(lane) { "muted" } else { "hidden" };
        lane[flag] != true && clip[flag] != true && contains(clip, frame)
    })
}

impl VideoState {
    fn source<'a>(&self, data: &'a Value, key: &str) -> Option<&'a Value> {
        let project = &data["project"];
        let source = &data[key];
        if source["revision"].as_u64()? != project["revision"].as_u64()? || self.project != id(project)
            || source["projectId"] != self.project || source["sequenceId"] != self.sequence { return None; }
        Some(source)
    }

    fn movie<'a>(&self, data: &'a Value, use_proxies: bool) -> Option<&'a Value> {
        self.source(data, "playback").filter(|s| (s["useProxies"] == true) == use_proxies
            && label(&s["compositionId"]) == self.switcher
            && (!s["live"].is_object() || self.playback.requested_start().is_none_or(|at| frame(&s["live"]["start"]) == at)))
    }

    fn preview_file<'a>(&self, data: &'a Value) -> Option<&'a str> {
        if self.preview_revision? != data["project"]["revision"].as_u64()? || data["preview"]["frame"].as_i64()? != self.cursor {
            return None;
        }
        self.source(data, "preview")?["file"].as_str()
    }
}

impl CreationPanel {
    // Transport uses the independent live channel. Keep editing on the normal writer.
    pub(in crate::creation::video) fn transport_ready(&self) -> bool {
        self.ready() || self.enabled && self.wire.scope().active && self.opening.is_none()
            && ["generate.confirm", "generate.status", "open"].iter().any(|op|
                self.wire.pending_args(op).is_some_and(|args| args["projectId"] == self.video.project))
    }

    // Still and play share a recipe at the same frame. Later seeks supersede an in-flight read.
    fn live_owner(&self) -> Option<Value> {
        let start = self.video.playback.requested_start()?;
        let proxies = self.form["useProxies"] == true;
        (self.transport_ready() && self.wire.pending_args("open").is_none() && self.page == CreationPage::Video && self.video.movie(&self.data, proxies).is_none()).then(|| {
            let mut owner = json!({"projectId":self.video.project, "revision":self.data["project"]["revision"],
                "sequenceId":self.video.sequence, "useProxies":proxies, "start":start});
            if !self.video.switcher.is_empty() { owner["compositionId"] = json!(self.video.switcher); }
            owner
        })
    }

    pub(in crate::creation) fn live_reply(&mut self, owner: &Value, mut payload: Value) {
        if self.live_owner().as_ref() != Some(owner) { return; }
        if payload["playback"].is_object() {
            self.data["playback"] = payload["playback"].take();
        } else {
            self.video.playback.stop();
            self.error = Some(payload["error"].as_str().unwrap_or("读取播放数据失败").to_owned());
        }
    }

    fn preview_playhead(&mut self, cx: &mut Context<Self>) {
        self.video.stop();
        self.video.preview_revision = self.data["project"]["revision"].as_u64();
        self.data["preview"] = Value::Null;
        self.send("preview", json!({"sequenceId":self.video.sequence, "frame":self.video.cursor}), cx);
    }

    fn prerender(&mut self, cx: &mut Context<Self>) {
        self.video.stop();
        self.video.switcher.clear();
        self.data["playback"] = Value::Null;
        self.send("playback", json!({"sequenceId":self.video.sequence,"useProxies":self.form["useProxies"] == true}), cx);
    }

    pub(super) fn monitor_marks(&self) -> &Value {
        &self.form["videoRange"][&self.video.project][&self.video.sequence]
    }

    pub(super) fn marked_interval(&self, length: i64) -> Option<Interval> {
        let marks = self.monitor_marks();
        (marks["loop"] == true || marks["in"].is_i64() || marks["out"].is_i64())
            .then(|| Interval::read(marks, length))
    }

    pub(super) fn set_mark(&mut self, mark: Mark, cx: &mut Context<Self>) {
        let Some(length) = self.sequence().map(extent) else { return };
        let marks = &mut self.form["videoRange"][&self.video.project][&self.video.sequence];
        let was_looping = marks["loop"] == true;
        Interval::edit(marks, mark, self.video.cursor, length);
        if !was_looping && marks["loop"] != true { return; }
        if self.video.playback.playing() {
            self.video.playback.pause();
            self.toggle_monitor(cx);
        } else if self.video.playing.take().is_some() {
            self.toggle_storyboard(cx);
        }
    }

    fn playback_start(&self) -> Option<(i64, Option<Interval>)> {
        let length = extent(self.sequence()?);
        if length == 0 { return None; }
        let at = self.video.cursor;
        let marks = self.monitor_marks();
        if marks["loop"] == true {
            let range = Interval::read(marks, length);
            let first = if (range.first..=range.last).contains(&at) { at } else { range.first };
            Some((first, Some(range)))
        } else { Some((if at >= length - 1 { 0 } else { at }, None)) }
    }

    pub(super) fn toggle_monitor(&mut self, cx: &mut Context<Self>) {
        if self.video.playback.playing() { self.video.playback.pause(); return; }
        if self.properties_pending() { self.flush_properties(cx); }
        let Some((first, repeat)) = self.playback_start() else {
            self.error = Some("时间线为空，请先添加片段。".into());
            return;
        };
        if repeat.is_some_and(|range| range.first == range.last) { self.timeline_seek(first); return; }
        if self.video.cursor != first { self.timeline_seek(first); }
        self.video.playing = None;
        self.video.preview_revision = None;
        self.error = None;
        self.video.playback.start(first, repeat);
        // Start the recipe read on the click itself. The render path also handles
        // seeks and a preview channel that was occupied at the time of the click.
        if let Some(owner) = self.live_owner() { self.request_live(owner, cx); }
    }

    pub(super) fn toggle_storyboard(&mut self, cx: &mut Context<Self>) {
        if self.video.playing.take().is_some() { return; }
        let Some((first, repeat)) = self.playback_start() else { return };
        self.timeline_seek(first);
        self.video.playback.stop();
        if repeat.is_some_and(|range| range.first == range.last) { return; }
        self.video.playing = Some((cx.background_executor().now(), first));
    }

    pub(super) fn advance_storyboard(&mut self, seq: &Value, window: &mut Window, cx: &App) {
        let Some((from, first)) = self.video.playing else { return };
        let elapsed = cx.background_executor().now().saturating_duration_since(from).as_secs_f64();
        let at = first + (elapsed * fps(seq)).floor() as i64;
        let length = extent(seq);
        let marks = self.monitor_marks();
        if marks["loop"] == true {
            self.video.cursor = Interval::read(marks, length).wrap(at);
        } else {
            let last = (length - 1).max(0);
            self.video.cursor = at.min(last);
            if at >= last { self.video.playing = None; return; }
        }
        window.request_animation_frame();
    }

    fn storyboard_asset(&self, seq: &Value) -> Option<&Value> {
        let at = self.video.cursor;
        let selected = owner(seq, &self.video.track);
        let key = selected.and_then(|t| preview_asset(t, at))
            .or_else(|| rows(&seq["tracks"]).iter().find_map(|t| preview_asset(t, at)))?;
        find(&self.data["project"]["assets"], key)
    }

    pub(super) fn video_monitor(&mut self, seq: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if !self.video.switcher.is_empty() && find(&seq["compositions"], &self.video.switcher).is_none() {
            self.video.switcher.clear();
        }
        let movie = if self.saving_properties() { None } else { self.video.movie(&self.data, self.form["useProxies"] == true) };
        if movie.is_none() && self.video.playback.needs_source() && !self.hover.wire.busy() {
            cx.defer_in(window, |this, _, cx| {
                if let Some(owner) = this.live_owner() { this.request_live(owner, cx); }
            });
        }
        let has_audio = movie.is_some_and(|m| m["hasAudio"] == true);
        let live = movie.is_some_and(|m| m["live"].is_object());
        self.video.playback.update(movie, seq, &mut self.video.cursor, &mut self.error, window, cx);
        let image = self.video.playback.view(self.program_angle(seq));
        let frame = self.video.cursor;
        let rate = fps(seq);
        let length = extent(seq);
        let looping = self.monitor_marks()["loop"] == true;
        let marked = self.marked_interval(length);
        let preview = self.video.preview_file(&self.data);
        let p = self.palette;
        let mut screen = studio::media_well().min_h_0().flex_1();
        let showing_movie = image.is_some();
        // The decoder and mix above keep advancing underneath the visual placeholder.
        let dots = self.clip_generation(id(seq), |key| generating_at(seq, key, frame), cx);
        let cover = if dots.is_some() { None } else {
            self.positioned_cover(seq, showing_movie || preview.is_some(), window, cx)
        };
        if let Some(dots) = dots {
            screen = screen.child(dots);
        } else if let Some(image) = image {
            screen = screen.child(img(image).absolute().inset_0().size_full().object_fit(ObjectFit::Contain));
        } else if let Some(path) = preview {
            // GPUI decodes local paths on its background executor. Scope the cache to
            // this still so changing frames or leaving the page releases its atlas image.
            screen = screen.image_cache(retain_all(format!("video-monitor-{path}")))
                .child(img(Path::new(path)).absolute().inset_0().size_full().object_fit(ObjectFit::Contain)
                    .with_fallback(|| div().child("预览图读取失败").into_any_element()));
        } else if cover.is_none() && let Some(asset) = self.storyboard_asset(seq) {
            let path = label(&asset["thumbnail"]);
            screen = if path.is_empty() { screen.child(label(&asset["name"]).to_owned()) }
                else { screen.child(img(Path::new(path)).absolute().inset_0().size_full().object_fit(ObjectFit::Contain)) };
        } else if cover.is_none() && length == 0 {
            screen = screen.gap_3().bg(rgb(p.colors().background))
                .child(studio::media_mark(true, p))
                .child(studio::caption("从素材栏插入片段，或在时间线添加轨道", p));
        }
        let mut placement = None;
        if let Some((cover, hint)) = cover {
            screen = screen.child(cover);
            placement = hint;
        }
        let expanded = self.video.desk.monitor;
        let forced = self.palette == NativePalette::Contrast;
        let compact = |button: style::Projected<Button>| button.px_1().h(px(32.)).text_size(type_px(15.));
        // Equal side slots keep the play button on the picture's centre line with or without sound.
        let side = || style::actions().gap_1().w(px(86.)).flex_grow(1.).min_w_0();
        let muted = self.video.playback.muted;
        let sound = side().when(movie.is_none() || has_audio, |d| {
            let mute = self.action("video-monitor-mute", if muted { "取消静音" } else { "静音" },
                window, cx, |this, _| this.video.playback.toggle_mute());
            d.child(studio::active(compact(mute), muted, p, window, cx))
        });
        let mut options = side().justify_end();
        for (key, title, tool) in [("range", "区间", Controls::Range), ("preview", "预览", Controls::Preview)] {
            let open = expanded == Some(tool);
            let button = self.action(format!("video-monitor-{key}-tools"), title, window, cx, move |this, _| {
                this.video.desk.monitor = (!open).then_some(tool);
            });
            options = options.child(studio::active(compact(button), open, p, window, cx));
        }
        let controls = style::actions().w_full().gap_1().flex_none().justify_center()
            .child(sound).child(self.shuttle(length, window, cx)).child(options);
        let caption = placement.unwrap_or_else(|| if showing_movie {
            let source = if !self.video.switcher.is_empty() { "多机位切台" } else if live { "直接合成" } else { "预渲染" };
            let sound = if !has_audio { "无音轨" } else if muted { "已静音" } else { "含混音" };
            format!("{source} · {sound}")
        } else if preview.is_some() { "精确预览".into() }
        else if self.video.playing.is_some() { "静音分镜预演".into() }
        else if length == 0 { String::new() } else { "分镜 · 视频封面".into() });
        let spec = format!("{} × {}  ·  {rate:.3} fps", seq["width"], seq["height"]);
        let head = div().w_full().flex().flex_none().gap_2().items_center()
            .child(studio::heading("节目").text_size(type_px(16.)).line_height(px(21.)).flex_none())
            .child(studio::caption(&caption, p).flex_1().truncate())
            .child(studio::caption(&spec, p).truncate());
        let panel = pane(p, cx).items_center().gap_1().p(px(9.))
            .child(head).child(screen)
            .child(self.program_time(seq, length, marked, window, cx))
            .child(controls);
        let extra = if expanded == Some(Controls::Range) {
            let range = Interval::read(self.monitor_marks(), length);
            let mut region = style::actions().justify_center().gap_1();
            for (key, title, mark) in [("in", "入点 I", Mark::In), ("out", "出点 O", Mark::Out),
                ("loop", "循环", Mark::Loop), ("clear", "清除", Mark::Clear)] {
                region = region.child(compact(self.action(format!("video-range-{key}"), title, window, cx,
                    move |this, cx| this.set_mark(mark, cx)).selected(matches!(mark, Mark::Loop) && looping)));
            }
            for (key, title, at) in [("in", "到入点", range.first), ("out", "到出点", range.last)] {
                region = region.child(compact(self.action(format!("video-jump-{key}"), title, window, cx,
                    move |this, _| this.timeline_seek(at))));
            }
            let span = format!("{} {}–{} 帧", if looping { "循环" } else { "入出点" }, range.first, range.last);
            Some((Controls::Range as usize, div().flex().flex_col().items_center().gap_1()
                .child(region.flex_none()).child(studio::caption(&span, p))))
        } else if expanded == Some(Controls::Preview) {
            let mut composite = style::actions().justify_center().gap_1()
                .child(compact(self.action("video-capture", "取帧入库", window, cx, |this, cx| {
                    this.video.stop();
                    this.send("frames.capture", json!({"sequenceId":this.video.sequence,"frame":this.video.cursor}), cx);
                })))
                .child(compact(self.action("video-monitor-preview", "精确预览", window, cx, Self::preview_playhead))
                    .tooltip(move |_, cx| cx.new(|_| StatusHint(
                        "按已保存版本在本机合成当前帧。长视频靠后的画面首次预览较慢。".into(), forced)).into()))
                .child(compact(self.action("video-prerender", "预渲染", window, cx, Self::prerender))
                    .tooltip(move |_, cx| cx.new(|_| StatusHint(
                        "在本机合成完整视频。完成后拖动播放头可静音寻帧，原件和导出尺寸保持。".into(), forced)).into()));
            if owner(seq, &self.video.track).is_some_and(|t| t["locked"] != true)
                && subject(seq, &self.video.track).is_some_and(|g| kind(g) == "aiVideo" && contains(g, frame)) {
                composite = composite.child(compact(self.action("video-capture-mark", "取帧作参考", window, cx, |this, cx| {
                    this.video.stop();
                    this.send("frames.capture", json!({"sequenceId":this.video.sequence,"frame":this.video.cursor,"trackId":this.video.track}), cx);
                })));
            }
            let toggle = if self.video.playing.is_some() { "暂停分镜" } else { "分镜预演" };
            Some((Controls::Preview as usize, composite.child(compact(self.action("video-play", toggle, window, cx, Self::toggle_storyboard)))))
        } else { None };
        panel.children(motion::drawer("monitor-options", extra, p, window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_screen_uses_the_visible_clip_and_an_exclusive_end() {
        let mut seq = json!({"tracks":[{"id":"lane","kind":"video","generations":[
            {"id":"a","kind":"aiVideo","start":30,"duration":60},
            {"id":"b","kind":"aiVideo","start":90,"duration":30}
        ]}]});
        for at in [29, 30, 89, 90, 120] {
            assert_eq!(generating_at(&seq, "a", at), (30..90).contains(&at));
        }
        assert!(!generating_at(&seq, "lane", 30));
        seq["tracks"][0]["hidden"] = json!(true);
        assert!(!generating_at(&seq, "a", 30));
    }

    #[test]
    fn live_recipe_follows_the_latest_seek_and_is_shared_with_play_at_that_frame() {
        let mut panel = CreationPanel::new(Default::default());
        panel.wire.set_scope(BusinessScope { epoch: 1, active: true, target: None, selection: 0 });
        panel.enabled = true;
        panel.page = CreationPage::Video;
        panel.data = json!({"project":{"id":"p","revision":7}});
        panel.video.project = "p".into();
        panel.video.sequence = "s".into();
        let request = panel.wire.request("generate.confirm", json!({"projectId":"p","sequenceId":"s","trackId":"clip"})).unwrap();
        assert!(!panel.ready() && panel.transport_ready());
        panel.video.seek(12);
        let old = panel.live_owner().unwrap();
        panel.wire.rejected(request.ticket);
        assert_eq!(old["start"], 12);
        panel.video.seek(21);
        let key = panel.live_owner().unwrap();
        assert_eq!(key["start"], 21);
        panel.live_reply(&old, json!({"playback":{"live":{"start":12}}}));
        assert!(panel.data["playback"].is_null());
        let mut movie = key.clone();
        movie["live"] = json!({"start":21, "width":16, "height":8, "video":{"sources":[], "graph":"color=red:s=16x8,setpts=N+21"}});
        panel.live_reply(&key, json!({"playback":movie}));
        panel.video.playback.start(21, None);
        assert!(panel.live_owner().is_none());
        assert_eq!(panel.video.movie(&panel.data, false), Some(&movie));
        assert_eq!(panel.video.cursor, 21);
        panel.video.switcher = "take".into();
        let switcher = panel.live_owner().unwrap();
        assert_eq!(switcher["compositionId"], "take");
        panel.video.switcher.clear();
        panel.live_reply(&switcher, json!({"playback": switcher}));
        assert_eq!(panel.video.movie(&panel.data, false), Some(&movie));
        panel.video.playback.pause();
        panel.video.playback.start(28, None);
        assert_eq!(panel.live_owner().unwrap()["start"], 28);
        panel.data["project"]["revision"] = json!(8);
        panel.live_reply(&key, json!({"error":"old"}));
        assert!(panel.error.is_none() && panel.video.movie(&panel.data, false).is_none());
        let pending = panel.live_owner().unwrap();
        panel.video.stop();
        panel.live_reply(&pending, json!({"error":"stopped"}));
        assert!(panel.error.is_none() && panel.live_owner().is_none());
        panel.video.seek(7);
        panel.live_reply(&pending, json!({"error":"旧位置已失效"}));
        assert!(panel.error.is_none());
        let current = panel.live_owner().unwrap();
        panel.live_reply(&current, json!({"error":"素材已离线"}));
        assert_eq!(panel.error.as_deref(), Some("素材已离线"));
        assert!(panel.live_owner().is_none());
    }

    #[test]
    fn loop_marks_include_both_frames_and_wrap_elapsed_time_without_drift() {
        let mut marks = Value::Null;
        Interval::edit(&mut marks, Mark::In, 24, 120);
        Interval::edit(&mut marks, Mark::Out, 59, 120);
        Interval::edit(&mut marks, Mark::Loop, 30, 120);
        let range = Interval::read(&marks, 120);
        assert_eq!((range.wrap(59), range.wrap(60), range.wrap(60 + 36 * 11 + 3)), (59, 24, 27));
        assert_eq!(Interval::read(&marks, 32).last, 31);
        Interval::edit(&mut marks, Mark::In, 85, 120);
        assert_eq!(Interval::read(&marks, 120), Interval { first: 85, last: 119 });
        Interval::edit(&mut marks, Mark::Clear, 85, 120);
        assert_eq!(Interval::read(&marks, 120), Interval { first: 0, last: 119 });
    }

    #[test]
    fn movie_survives_scrubbing_only_on_its_own_project_revision_and_sequence() {
        let mut state = VideoState { project: "p".into(), sequence: "s".into(), ..Default::default() };
        let data = json!({"project":{"id":"p","revision":3},
            "playback":{"projectId":"p","revision":3,"sequenceId":"s","file":"/project/proxy.mp4","hasAudio":true}});
        state.seek(191);
        assert_eq!(state.movie(&data, false).unwrap()["file"], "/project/proxy.mp4");
        assert!(state.movie(&data, true).is_none());
        for (key, value) in [("projectId", json!("q")), ("revision", json!(2)), ("sequenceId", json!("s2"))] {
            let mut stale = data.clone();
            stale["playback"][key] = value;
            assert!(state.movie(&stale, false).is_none());
        }
        state.switch("other");
        assert!(state.movie(&data, false).is_none());
    }

    #[test]
    fn exact_still_belongs_to_one_revision_sequence_frame_and_visible_visit() {
        let mut state = VideoState { project: "p".into(), sequence: "s".into(), cursor: 7, preview_revision: Some(3), ..Default::default() };
        let data = json!({"project":{"id":"p","revision":3},
            "preview":{"projectId":"p","revision":3,"sequenceId":"s","frame":7,"file":"still.png"}});
        assert_eq!(state.preview_file(&data), Some("still.png"));
        for (key, value) in [("projectId", json!("q")), ("revision", json!(2)), ("sequenceId", json!("s2")), ("frame", json!(6))] {
            let mut stale = data.clone();
            stale["preview"][key] = value;
            assert_eq!(state.preview_file(&stale), None);
        }
        state.seek(8);
        state.seek(7);
        assert_eq!(state.preview_file(&data), None);
        state.preview_revision = Some(3);
        state.stop();
        assert_eq!(state.preview_file(&data), None);
    }
}
