//! Playback and scrubbing share the current composition. A cached movie is optional.
use super::*;
use crate::controls::StatusHint;
use gpui::{ObjectFit, StyledImage, img, retain_all};
use std::path::Path;

mod transform;

// Both marks name visible frames. The out point stays on screen for a full frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Interval {
    pub(super) first: i64,
    pub(super) last: i64,
}

#[derive(Clone, Copy)]
enum Mark { In, Out, Loop, Clear }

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
            && label(&s["compositionId"]) == self.switcher)
    }

    fn preview_file<'a>(&self, data: &'a Value) -> Option<&'a str> {
        if self.preview_revision? != data["project"]["revision"].as_u64()? || data["preview"]["frame"].as_i64()? != self.cursor {
            return None;
        }
        self.source(data, "preview")?["file"].as_str()
    }
}

impl CreationPanel {
    // One recipe covers every playhead position in this revision. A drag can
    // replace the requested frame without waiting for the read to finish.
    fn live_owner(&self) -> Option<Value> {
        let proxies = self.form["useProxies"] == true;
        (self.ready() && self.page == CreationPage::Video && self.video.playback.needs_source()
            && self.video.movie(&self.data, proxies).is_none()).then(|| {
            let mut owner = json!({"projectId":self.video.project, "revision":self.data["project"]["revision"],
                "sequenceId":self.video.sequence, "useProxies":proxies});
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

    fn set_mark(&mut self, mark: Mark, cx: &mut Context<Self>) {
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

    pub(super) fn toggle_monitor(&mut self, _cx: &mut Context<Self>) {
        if self.video.playback.playing() { self.video.playback.pause(); return; }
        let Some((first, repeat)) = self.playback_start() else { return };
        if repeat.is_some_and(|range| range.first == range.last) { self.video.seek(first); return; }
        if self.video.cursor != first { self.video.seek(first); }
        self.video.playing = None;
        self.video.preview_revision = None;
        self.error = None;
        self.video.playback.start(first, repeat);
    }

    pub(super) fn toggle_storyboard(&mut self, cx: &mut Context<Self>) {
        if self.video.playing.take().is_some() { return; }
        let Some((first, repeat)) = self.playback_start() else { return };
        self.video.seek(first);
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
        let selected = find(&seq["tracks"], &self.video.track);
        let key = selected.and_then(|t| preview_asset(t, at))
            .or_else(|| rows(&seq["tracks"]).iter().find_map(|t| preview_asset(t, at)))?;
        find(&self.data["project"]["assets"], key)
    }

    pub(super) fn video_monitor(&mut self, seq: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if !self.video.switcher.is_empty() && find(&seq["compositions"], &self.video.switcher).is_none() {
            self.video.switcher.clear();
        }
        let movie = self.video.movie(&self.data, self.form["useProxies"] == true);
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
        let marks = self.monitor_marks();
        let range = Interval::read(marks, length);
        let looping = marks["loop"] == true;
        let preview = self.video.preview_file(&self.data);
        let mut screen = div().relative().w_full().min_w_0().min_h_0().flex_1().flex().items_center().justify_center()
            .overflow_hidden().bg(rgb(0));
        let showing_movie = image.is_some();
        let cover = self.positioned_cover(seq, showing_movie || preview.is_some(), window, cx);
        if let Some(image) = image {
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
                else { screen.child(self.thumb(path, 352., 198.).max_w_full().max_h_full()) };
        }
        let mut placement = None;
        if let Some((cover, hint)) = cover {
            screen = screen.child(cover);
            placement = hint;
        }
        let toggle = if self.video.playing.is_some() { "暂停分镜" } else { "分镜预演" };
        let forced = self.palette == NativePalette::Contrast;
        let compact = |button: style::Projected<Button>| button.px_1().h(px(32.)).text_size(px(15.));
        let controls = style::actions().justify_center().gap_1()
            .child(compact(self.action("video-begin", "首帧", window, cx, |this, _| this.timeline_seek(0))))
            .child(compact(self.action("video-prev", "−1 帧", window, cx, |this, _| this.timeline_seek(this.video.cursor - 1))))
            .child(compact(self.action("video-monitor-play", if self.video.playback.playing() { "暂停" } else { "播放" },
                window, cx, Self::toggle_monitor)))
            .child(compact(self.action("video-next", "+1 帧", window, cx, |this, _| this.timeline_seek(this.video.cursor + 1))))
            .child(compact(self.action("video-end", "末帧", window, cx, move |this, _| this.timeline_seek(length - 1))));
        let mut region = style::actions().justify_center().gap_1();
        for (key, title, mark) in [("in", "设入点", Mark::In), ("out", "设出点", Mark::Out),
            ("loop", "循环", Mark::Loop), ("clear", "清除", Mark::Clear)] {
            region = region.child(compact(self.action(format!("video-range-{key}"), title, window, cx,
                move |this, cx| this.set_mark(mark, cx)).selected(matches!(mark, Mark::Loop) && looping)));
        }
        for (key, title, at) in [("in", "到入点", range.first), ("out", "到出点", range.last)] {
            region = region.child(compact(self.action(format!("video-jump-{key}"), title, window, cx,
                move |this, _| this.timeline_seek(at))));
        }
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
                    "在本机合成整条短片。完成后拖动播放头可静音寻帧，原件和导出尺寸保持。".into(), forced)).into()));
        if find(&seq["tracks"], &self.video.track).is_some_and(|track|
            kind(track) == "aiVideo" && track["locked"] != true && contains(track, frame)) {
            composite = composite.child(compact(self.action("video-capture-mark", "取帧作参考", window, cx, |this, cx| {
                this.video.stop();
                this.send("frames.capture", json!({"sequenceId":this.video.sequence,"frame":this.video.cursor,"trackId":this.video.track}), cx);
            })));
        }
        let muted = self.video.playback.muted;
        composite = composite.child(compact(self.action("video-play", toggle, window, cx, Self::toggle_storyboard)));
        if movie.is_none() || has_audio {
            composite = composite.child(compact(self.action("video-monitor-mute", if muted { "取消静音" } else { "静音" },
                window, cx, |this, _| this.video.playback.toggle_mute()).selected(muted)));
        }
        let caption = placement.unwrap_or_else(|| if showing_movie {
            let source = if !self.video.switcher.is_empty() { "多机位切台" } else if live { "直接合成" } else { "预渲染" };
            let sound = if !has_audio { "无音轨" } else if muted { "已静音" } else { "含混音" };
            format!("{source} · {sound}")
        } else if preview.is_some() { "已保存版本 · 当前帧合成".into() } else { "静音分镜预演 · 视频显示封面".into() });
        let range = format!(" · {} {}–{} 帧", if looping { "循环" } else { "入出点" }, range.first, range.last);
        pane(self.palette, cx).items_center().gap_1()
            .child(screen)
            .child(format!("{:.3} s  ·  第 {frame} 帧  /  {:.3} s", frame as f64 / rate, length as f64 / rate))
            .child(controls).child(region).child(composite)
            .child(div().flex().max_w_full().text_size(px(14.)).text_color(rgb(self.palette.colors().muted))
                .child(div().min_w_0().truncate().child(caption)).child(div().flex_none().child(range)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_live_recipe_serves_latest_seek_and_does_not_cross_revisions_or_resume_after_stop() {
        let mut panel = CreationPanel::new(Default::default());
        panel.wire.set_scope(BusinessScope { epoch: 1, active: true, target: None, selection: 0 });
        panel.enabled = true;
        panel.page = CreationPage::Video;
        panel.data = json!({"project":{"id":"p","revision":7}});
        panel.video.project = "p".into();
        panel.video.sequence = "s".into();
        panel.video.seek(12);
        let key = panel.live_owner().unwrap();
        let mut movie = key.clone();
        movie["live"] = json!({"width":16, "height":8, "video":{"sources":[], "graph":"color=red:s=16x8"}});
        panel.video.seek(21);
        panel.live_reply(&key, json!({"playback":movie}));
        assert_eq!(panel.video.movie(&panel.data, false), Some(&movie));
        assert_eq!(panel.video.cursor, 21);
        panel.video.switcher = "take".into();
        let switcher = panel.live_owner().unwrap();
        assert_eq!(switcher["compositionId"], "take");
        panel.video.switcher.clear();
        panel.live_reply(&switcher, json!({"playback": switcher}));
        assert_eq!(panel.video.movie(&panel.data, false), Some(&movie));
        panel.data["project"]["revision"] = json!(8);
        panel.live_reply(&key, json!({"error":"old"}));
        assert!(panel.error.is_none() && panel.video.movie(&panel.data, false).is_none());
        let pending = panel.live_owner().unwrap();
        panel.video.stop();
        panel.live_reply(&pending, json!({"error":"stopped"}));
        assert!(panel.error.is_none() && panel.live_owner().is_none());
        panel.video.seek(7);
        panel.live_reply(&pending, json!({"error":"素材已离线"}));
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
