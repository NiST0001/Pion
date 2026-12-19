//! The ruler, lanes and pointer all share one measured, horizontally scrolling origin.
use super::*;
use crate::controls::{RowBand, RowGrid};
use gpui::{Bounds, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, ScrollEvent, point};
use std::ops::Range;

mod clips;
mod drag;
mod lanes;
mod menu;
pub(super) use menu::Menu;
mod ripple;
mod ruler;
mod shortcuts;
mod timecode;
pub(super) use timecode::Clock;
mod waveform;
use clips::{Action as ClipAction, CLIPS};
use drag::snap_points;

const RULER: f32 = 32.;
pub(super) const LANE: f32 = 64.;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Controls { Tracks, Generate, Seek, Drag }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Pointer {
    #[default] Select,
    Cut,
    Ripple,
}

#[derive(Clone, Copy, PartialEq)]
enum Edge { Head, Body, Tail }

#[derive(Clone)]
enum Target {
    Seek,
    Block { clip: Option<String>, edge: Edge },
    Mark(&'static str, String),
    Asset(AssetDrag),
}

#[derive(Clone)]
struct AssetDrag {
    key: String,
    version_track: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Placement { Clip, Frame, CutFrame }

enum Destination {
    Lane(String),
    Insert { index: usize, lane: Value },
}

impl Destination {
    fn key(&self) -> &str {
        match self { Self::Lane(key) => key, Self::Insert { lane, .. } => id(lane) }
    }
}

pub(super) struct Drag {
    target: Target,
    anchor: i64,
    origin_y: Pixels,
    delta: i64,
    destination: Option<Destination>,
    still: bool,
    snap: bool,
    scale_key: bool,
    points: Vec<i64>,
    edges: Vec<i64>,
    ids: Vec<String>,
    revision: Value,
}

#[cfg(test)]
fn edge_drag(clip: Option<&str>, edge: Edge, delta: i64) -> Drag {
    Drag { target: Target::Block { clip: clip.map(str::to_owned), edge }, anchor: 0, origin_y: px(0.), delta, destination: None, still: false,
        snap: true, scale_key: false, points: vec![], edges: vec![], ids: vec![], revision: json!(1) }
}

// Keep the same snapped grid and ancestor clip for layout, drag feedback and release.
pub(super) struct LaneViewport {
    visible: Range<usize>,
    grid: RowGrid,
    clip: Bounds<Pixels>,
}

impl LaneViewport {
    fn at(&self, position: Point<Pixels>) -> Option<usize> {
        if !self.clip.contains(&position) { return None; }
        self.visible.clone().find(|&i| self.grid.bounds(i).contains(&position))
    }

    // Hit-test the original grid even while the monitor shows the projected lane.
    // A horizontal drag along a seam must not create a track.
    fn insertion(&self, point: Point<Pixels>, origin_y: Pixels) -> Option<usize> {
        if self.visible.is_empty() || (point.y - origin_y).abs() < px(8.)
            || point.x < self.clip.left() || point.x >= self.clip.right() { return None; }
        let height = self.grid.bounds(0).size.height;
        if point.y < self.clip.top() - height || point.y > self.clip.bottom() + height { return None; }
        if point.y <= self.clip.top() { return Some(self.visible.start); }
        if point.y >= self.clip.bottom().min(self.grid.bounds(self.visible.end).top()) { return Some(self.visible.end); }
        (self.visible.start..=self.visible.end).find(|&i| (self.grid.bounds(i).top() - point.y).abs() <= px(8.))
    }
}

// Round once to GPUI pixels, using the same frame scale for all lane geometry.
fn x_at(frame: i64, scale: f64) -> f32 { (frame as f64 * scale) as f32 }

impl layout::Desk {
    fn lane_height(&self) -> f32 { LANE + 8. * self.lane_zoom as f32 }

    fn zoom_tracks(&mut self, step: i32, y: Pixels, window: &Window) {
        let old = window.pixel_snap(px(self.lane_height()));
        self.lane_zoom = (self.lane_zoom + step).clamp(-3, 12);
        let height = window.pixel_snap(px(self.lane_height()));
        // Preserve the fractional row under the pointer. The scroll range is
        // recomputed at the new pitch on the next prepaint.
        let port = self.tracks.bounds();
        let anchor = (y - port.top()).clamp(px(0.), port.size.height);
        let row = (anchor - self.tracks.offset().y) / old;
        self.tracks.set_offset(point(px(0.), (anchor - height * row).min(px(0.))));
    }

    fn scroll_tracks(&self, delta: Pixels) {
        let y = (self.tracks.offset().y + delta).clamp(-self.tracks.max_offset().y, px(0.));
        self.tracks.set_offset(point(px(0.), y));
    }
}

#[derive(Clone, Copy)]
enum Zoom { Step(i32), Fit, Frame }

impl VideoState {
    fn pixels_per_second(&self) -> f64 { 48. * 2.0f64.powi(self.zoom) }

    // Captured drags may cross frame zero: a ripple head can reveal earlier
    // source frames while its timeline start stays at zero.
    fn time_at(&self, x: Pixels, rate: f64) -> i64 {
        let distance = x.as_f32() as f64 - self.timeline_origin().as_f32() as f64;
        (distance * rate / self.pixels_per_second()).round() as i64
    }

    fn timeline_origin(&self) -> Pixels {
        self.lanes.as_ref().map(|v| v.grid.bounds(0).left())
            .unwrap_or_else(|| self.timeline.bounds().left() + self.timeline.offset().x)
    }

    fn width(&self, length: i64, rate: f64) -> f32 {
        let pps = self.pixels_per_second();
        (length.max(self.cursor) as f64 * (pps / rate) + pps * 4.).max(pps * 20.).max(800.) as f32
    }

    fn zoom_at(&mut self, zoom: Zoom, pointer: Option<Pixels>, length: i64, rate: f64) {
        let viewport = self.timeline.bounds().size.width.as_f32() as f64;
        let old = self.pixels_per_second();
        let offset = self.timeline.offset().x.as_f32() as f64;
        let cursor = offset + self.cursor as f64 * (old / rate);
        let x = pointer.map(|p| (p - self.timeline.bounds().left()).as_f32().max(0.) as f64)
            .unwrap_or(if (0.0..viewport).contains(&cursor) { cursor } else { viewport * 0.5 });
        let frame_zoom = rate.log2().ceil() as i32; // At least 48 px per frame, also at high rates.
        self.zoom = match zoom {
            Zoom::Fit if length == 0 => 0,
            Zoom::Fit => (viewport * 0.95 * rate / (length as f64 * 48.)).log2().floor() as i32,
            Zoom::Step(step) => self.zoom + step,
            Zoom::Frame => frame_zoom,
        }.clamp(-12, frame_zoom.max(5));
        // The ScrollHandle still reports the previous layout's range while zooming in.
        let next = match zoom {
            Zoom::Fit => 0.,
            Zoom::Frame => x - self.cursor as f64 * (self.pixels_per_second() / rate),
            Zoom::Step(_) => x - (x - offset) * self.pixels_per_second() / old,
        };
        let min = (viewport - self.width(length, rate) as f64).min(0.);
        self.timeline.set_offset(point(px(next.clamp(min, 0.) as f32), px(0.)));
    }

    // Hold the cut steady within the viewport; page only on a crossing or loop.
    pub(super) fn reveal_cursor(&self, rate: f64) {
        let width = self.timeline.bounds().size.width.as_f32();
        let left = x_at(self.cursor, self.pixels_per_second() / rate);
        if !(0.0..width).contains(&(left + self.timeline.offset().x.as_f32())) {
            self.timeline.set_offset(point(px((width * 0.5 - left).min(0.)), px(0.)));
        }
    }

    fn pan(&self, x: f32) {
        self.timeline.set_offset(point(px(x).clamp(-self.timeline.max_offset().x, px(0.)), px(0.)));
    }
}

impl CreationPanel {
    fn timeline_zoom(&mut self, step: Zoom, at: Option<Pixels>) {
        let Some(seq) = self.sequence() else { return };
        let (length, rate) = (extent(seq), fps(seq));
        self.video.pan_wheel.cancel();
        self.video.zoom_at(step, at, length, rate);
    }

    pub(super) fn timeline_seek(&mut self, frame: i64) {
        let Some(rate) = self.sequence().map(fps) else { return };
        self.video.seek(frame);
        self.video.reveal_cursor(rate);
    }

    fn timeline_wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.prevent_default();
        cx.stop_propagation();
        if !self.ready() || self.video.drag.is_some() { return; }
        let d = event.delta.pixel_delta(window.line_height());
        // Some platforms already rotate Shift+wheel onto X.
        let delta = if d.x.abs() > d.y.abs() { d.x } else { d.y };
        if delta == px(0.) { return; }
        let step = if delta > px(0.) { 1 } else { -1 };
        let mods = event.modifiers;
        let immediate = cx.reduce_motion() || self.palette == NativePalette::Contrast || crate::controls::precise_scroll(event);
        if mods.control && mods.shift {
            let tracks = &self.video.desk.tracks;
            let y = tracks.offset().y;
            let next = self.video.track_wheel.wheel(y.as_f32(), delta.as_f32(), (-tracks.max_offset().y.as_f32(), 0.), immediate);
            self.video.desk.scroll_tracks(px(next) - y);
        } else if mods.control {
            self.video.track_wheel.cancel();
            self.video.desk.zoom_tracks(step, event.position.y, window);
        } else if mods.alt {
            self.timeline_zoom(Zoom::Step(step), Some(event.position.x));
        } else {
            let timeline = &self.video.timeline;
            let next = self.video.pan_wheel.wheel(timeline.offset().x.as_f32(), delta.as_f32(),
                (-timeline.max_offset().x.as_f32(), 0.), immediate);
            self.video.pan(next);
        }
        cx.notify();
    }

    fn track_choices(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut add = style::actions().gap_1();
        for k in ["video", "audio"] {
            add = add.child(self.action(format!("video-add-{k}"), &format!("＋ {}", track_name(k)), window, cx,
                move |this, cx| this.add_track(k, cx)).px_2().text_size(px(15.)));
        }
        add
    }

    fn generation_choices(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut add = style::actions().gap_1();
        for &(mode, name) in [("aiVideo", "视频分镜")].iter().chain(inspector::AUDIO_MODES) {
            add = add.child(self.action(format!("video-add-{mode}"), &format!("＋ {name}"), window, cx,
                move |this, cx| this.add_generation(mode, cx)).px_2().text_size(px(15.)));
        }
        add
    }

    pub(super) fn video_timeline(&mut self, seq: Value, heights: layout::Heights, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        if self.video.drag.is_some() {
            self.video.pan_wheel.cancel();
            self.video.track_wheel.cancel();
        }
        if let Some(x) = self.video.pan_wheel.advance(self.video.timeline.offset().x.as_f32(), false, window) {
            self.video.pan(x);
        }
        let y = self.video.desk.tracks.offset().y;
        if let Some(next) = self.video.track_wheel.advance(y.as_f32(), false, window) {
            self.video.desk.scroll_tracks(px(next) - y);
        }
        let empty = rows(&seq["tracks"]).is_empty();
        let current = self.video.desk.timeline;
        let focus = window.use_keyed_state("video-timeline-keys", cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
        let mut edit = style::actions().gap_1().child(studio::heading("时间线").mr_2());
        for (tool, label, hint) in [
            (Pointer::Select, "V 选择", "左右移时，上下换轨，拖到轨道边缘新建同类轨，拖两端裁减；Ctrl+单击加选"),
            (Pointer::Cut, "C 裁减", "单击片段切分或切镜，拖两端裁减"),
            (Pointer::Ripple, "X 波纹", "拖动普通片段的前半或后半，波纹裁减对应一端，后续片段同步移动"),
        ] {
            let focus = focus.clone();
            let button = self.action(("video-pointer", tool as usize), label, window, cx,
                move |this, _| this.video.desk.pointer = tool)
                .px_2().text_size(px(15.)).accessibility_label(format!("{label} · {hint}"))
                .tooltip(move |_, cx| cx.new(|_| crate::controls::StatusHint(hint.into(), p == NativePalette::Contrast)).into())
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.focus(&focus, cx);
                    window.prevent_default();
                });
            edit = edit.child(studio::active(button, self.video.desk.pointer == tool, p, window, cx));
        }
        for (tool, title) in [(Controls::Tracks, "＋ 轨道"), (Controls::Generate, "＋ 生成片段"), (Controls::Seek, "时间码定位"),
            (Controls::Drag, "拖动选项")] {
            if tool == Controls::Tracks && empty { continue; }
            let open = current == Some(tool);
            let button = self.action(("timeline-tools", tool as usize), title, window, cx, move |this, _| {
                this.video.desk.timeline = (!open).then_some(tool);
            }).px_2().on_any_mouse_down(|_, window, _| window.prevent_default());
            edit = edit.child(studio::active(button, open, p, window, cx));
        }
        let mut tools = style::actions().gap_1();
        for (key, title, zoom) in [("-1", "缩小", Zoom::Step(-1)), ("1", "放大", Zoom::Step(1)),
            ("0", "全片", Zoom::Fit), ("frame", "单帧", Zoom::Frame)] {
            tools = tools.child(self.action(format!("video-zoom-{key}"), title, window, cx,
                move |this, _| this.timeline_zoom(zoom, None)).px_2());
        }
        for (dir, title) in [(-1, "←"), (0, "播放头"), (1, "→")] {
            tools = tools.child(self.action(format!("video-pan-{dir}"), title, window, cx, move |this, _| {
                let width = this.video.timeline.bounds().size.width.as_f32();
                let x = if dir == 0 {
                    let rate = this.sequence().map(fps).unwrap_or(1.);
                    width * 0.5 - x_at(this.video.cursor, this.video.pixels_per_second() / rate)
                } else { this.video.timeline.offset().x.as_f32() - dir as f32 * width * 0.75 };
                this.video.pan(x);
            }).px_2());
        }
        let mut panel = pane(p, cx).flex_grow(1. - heights.monitor_share).flex_shrink_0()
            .child(style::actions().justify_between().child(edit).child(tools));
        if empty { panel = panel.child(self.track_choices(window, cx)); }
        let options = match current {
            Some(Controls::Tracks) if !empty => {
                let mut actions = self.track_choices(window, cx);
                if let Some(lane) = owner(&seq, &self.video.track) {
                    if lane["locked"] != true {
                        actions = actions.child(self.prop(lane, "name", "轨道名称", window, cx).w(px(144.)));
                    }
                    actions = actions.child(self.track_actions(lane, window, cx));
                }
                Some(actions)
            }
            Some(Controls::Generate) => Some(self.generation_choices(window, cx)),
            Some(Controls::Seek) => Some(self.timecode_controls(&seq, window, cx)),
            Some(Controls::Drag) => Some(style::actions()
                .child(self.action("video-scale", if self.video.scale { "AI 时长 · 等比缩放" } else { "AI 时长 · 保留时点" }, window, cx,
                    |this, _| this.video.scale = !this.video.scale).selected(self.video.scale))
                .child(self.action("video-snap", if self.video.snap { "✓ 吸附切点 · AI 模型时长" } else { "素材逐帧 · AI 整秒" }, window, cx,
                    |this, _| this.video.snap = !this.video.snap).selected(self.video.snap))),
            _ => None,
        };
        let options = current.zip(options).map(|(tool, row)| (tool as usize, row));
        panel = panel.children(motion::drawer("timeline-options", options, p, window, cx));
        if let Some(asset) = find(&self.data["project"]["assets"], &self.video.asset) {
            let key = ElementId::from(format!("video-drag-{}", id(asset)));
            let title = match kind(asset) {
                "image" => "拖到视频轨插图；拖到分镜上方切镜放图，下方仅放图",
                "audio" => "拖至音频轨", _ => "拖至视频轨",
            };
            let cover = label(&asset["thumbnail"]);
            let handle = div().id(key.clone()).flex().flex_wrap().items_center().gap_1().px_2().min_h(px(40.))
                .min_w_0().max_w_full().rounded(px(10.)).text_size(px(14.)).line_height(px(20.))
                .when(!cover.is_empty(), |d| d.child(self.thumb(cover, 44., 34.)))
                .child(div().max_w(px(140.)).truncate().child(label(&asset["name"]).to_owned())).child(title);
            let handle = self.video_asset_source(self.asset_source(handle, asset, cx), asset, cx);
            panel = panel.child(style::actions().child(style::selection_feedback(handle, key,
                self.wire.scope().epoch, self.ready(), 10., p, window, cx).with_images()));
        }
        // Selection changes on pointer-down. Keep the grabbed lane under the pointer.
        let selection = self.clip_actions(&seq, window, cx);
        let menu = self.lane_menu(&seq, window, cx);
        panel.child(self.video_lanes(seq, focus, heights.tracks, cx)).child(selection).children(menu)
    }
}

#[cfg(test)]
#[test]
fn frame_zoom_keeps_adjacent_ticks_addressable_at_fractional_and_high_rates() {
    for rate in [24000. / 1001., 30000. / 1001., 120000. / 1001., 240.] {
        let mut ui = VideoState { cursor: 107892, ..Default::default() };
        ui.zoom_at(Zoom::Frame, None, 200000, rate);
        let scale = ui.pixels_per_second() / rate;
        assert!((48.0..96.0).contains(&scale));
        for n in [ui.cursor - 1, ui.cursor, ui.cursor + 1] {
            let at = ui.timeline.offset().x + px(x_at(n, scale));
            assert_eq!(ui.time_at(at, rate), n);
        }
    }
}
