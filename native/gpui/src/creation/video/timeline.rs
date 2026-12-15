//! The ruler, lanes and pointer all share one measured, horizontally scrolling origin.
use super::*;
use crate::controls::{RowBand, RowGrid, slider::{SliderInput, capture_slider}};
use gpui::{Bounds, DispatchPhase, KeyDownEvent, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, ScrollEvent, canvas, point};
use std::ops::Range;

mod clips;
mod ruler;
mod shortcuts;
mod timecode;
pub(super) use timecode::Clock;
mod waveform;
use clips::{Action as ClipAction, CLIPS};

const RULER: f32 = 32.;
const LANE: f32 = 64.;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Controls { Tracks, Seek, Drag, Help }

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

impl AssetDrag {
    fn new(source: &Value) -> Self {
        let version_track = ai(source).then(|| id(source).to_owned());
        let key = if ai(source) { label(&source["selectedId"]) } else { id(source) };
        Self { key: key.to_owned(), version_track }
    }

    fn conversion(&self, target: &str, at: i64) -> Option<Value> {
        Some(command(self.version_track.as_deref()?, "version.convert",
            json!({"assetId":self.key, "targetTrackId":target, "start":at})))
    }
}

// Keep the same snapped grid and ancestor clip for layout, drag feedback and release.
pub(super) struct LaneViewport {
    visible: Range<usize>,
    grid: RowGrid,
    clip: Bounds<Pixels>,
}

#[derive(Clone, Copy)]
struct Lane {
    clip: Bounds<Pixels>,
    rate: f64,
    scale: f64,
}

// Round once to GPUI pixels, using the same frame scale for all lane geometry.
fn x_at(frame: i64, scale: f64) -> f32 { (frame as f64 * scale) as f32 }

impl Lane {
    fn intersects(self, x: f32, y: f32, w: f32, h: f32) -> bool {
        px(x) < self.clip.right() && px(x + w) > self.clip.left()
            && px(y) < self.clip.bottom() && px(y + h) > self.clip.top()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Placement { Clip, Frame, CutFrame }

fn placement(track: &Value, asset: &str, raw: i64, snapped: i64, upper: bool) -> Option<(i64, Placement)> {
    if track["locked"] == true || track["linkedTrackId"].is_string() { return None; }
    if kind(track) == "aiVideo" && asset == "image" {
        let at = if contains(track, snapped) { snapped } else { raw };
        return contains(track, at).then_some((at, if upper { Placement::CutFrame } else { Placement::Frame }));
    }
    (kind(track) == asset && !ai(track)).then_some((snapped, Placement::Clip))
}

fn marker_time(group: &str, m: &Value) -> i64 {
    if group == "shots" { start(m) } else { frame(&m["at"]) }
}

// Snapshot the visible cut positions once per gesture. Positions in the ruler are absolute.
fn snap_points(seq: &Value) -> Vec<i64> {
    let mut points = vec![0];
    for t in rows(&seq["tracks"]) {
        for clip in rows(&t["clips"]) { points.extend([start(clip), end(clip)]); }
        if !ai(t) { continue; }
        points.extend([start(t), end(t)]);
        for group in ["shots", "frames", "cues"] {
            points.extend(rows(&t[group]).iter().map(|m| marker_time(group, m))
                .filter(|&at| at < duration(t)).map(|at| start(t) + at));
        }
    }
    points.sort_unstable();
    points.dedup();
    points
}

fn snap_shift(points: &[i64], at: i64, px_per_frame: f64) -> Option<i64> {
    let index = points.partition_point(|&n| n < at);
    points[index.saturating_sub(1)..(index + 1).min(points.len())].iter().map(|&n| n - at)
        .min_by_key(|d| d.abs()).filter(|d| d.abs() as f64 * px_per_frame <= 8.)
}

pub(super) struct Drag {
    target: Target,
    anchor: i64,
    delta: i64,
    snap: bool,
    scale_key: bool,
    points: Vec<i64>,
    edges: Vec<i64>,
    ids: Vec<String>,
    revision: Value,
}

impl Drag {
    pub(super) fn preview(&self, original: &Value, ui: &VideoState) -> Option<Value> {
        if self.delta == 0 || matches!(self.target, Target::Seek | Target::Asset(_)) { return None; }
        self.project(original, ui).ok().map(|(seq, _, _)| seq)
    }

    // Derive both the in-memory preview and the one committed operation from the same range.
    fn project(&self, original: &Value, ui: &VideoState) -> Result<(Value, Value, i64), String> {
        let mut seq = original.clone();
        let track = list(&mut seq, "tracks").iter_mut().find(|t| id(t) == ui.track).ok_or("请选择轨道")?;
        let shift = |n: i64| (n + self.delta).max(0);
        let (op, args, cursor) = match &self.target {
            Target::Seek | Target::Asset(_) => unreachable!(),
            Target::Block { clip: Some(key), edge } => {
                let c = find(&track["clips"], key).ok_or("请选择片段")?;
                let (mut at, mut length) = (start(c), duration(c));
                let image = kind(track) == "image";
                let retimed = c["speed"].is_number() || !rows(&c["speedKeys"]).is_empty();
                let offset = c["offset"].as_f64().unwrap_or_default();
                match edge {
                    Edge::Body => {
                        let first = self.edges.iter().copied().min().unwrap_or(at);
                        let delta = self.delta.max(-first);
                        for (source, clip) in clips::members(original, &self.ids) {
                            set_range(&mut seq, id(source), Some(id(clip)), start(clip) + delta, duration(clip), None)?;
                        }
                        return Ok((seq, clips::edit("clips.move", &self.ids, Some(delta), None), at + delta));
                    }
                    Edge::Tail => length = shift(length).max(1),
                    Edge::Head => {
                        let room = if image || retimed { at } else { at.min(offset.floor() as i64) };
                        let delta = self.delta.clamp(-room, length - 1);
                        at += delta;
                        length -= delta;
                    }
                }
                let mut args = json!({"id":key,"start":at,"duration":length});
                // Let retimeRange own the exact source phase and any turns across the cut.
                let delta = at - start(c);
                let preview_offset = if retimed { None } else if let Some(n) = c["offset"].as_i64() {
                    args["offset"] = json!(if image { 0 } else { n + delta });
                    Some(args["offset"].clone())
                } else { Some(json!(if image { 0. } else { offset + delta as f64 })) };
                set_range(&mut seq, &ui.track, Some(key), at, length, preview_offset)?;
                ("clip.trim", args, if *edge == Edge::Tail { at + length - 1 } else { at })
            }
            Target::Block { clip: None, edge } => {
                let edit = if *edge == Edge::Body {
                    let at = shift(start(track));
                    track["start"] = json!(at);
                    ("track.move", json!({"start":at}), at)
                } else {
                    let head = *edge == Edge::Head;
                    let raw = if head { (duration(track) - self.delta).clamp(1, end(track)) }
                        else { shift(duration(track)).max(1) };
                    let length = if self.snap { snap_track_duration(original, track, raw) } else { raw };
                    let scale = ui.scale || self.scale_key;
                    resize_track(track, length, scale, head)?;
                    let mut args = json!({"duration":raw,"scale":scale,"snap":self.snap});
                    if head { args["head"] = json!(true); }
                    ("track.resize", args, if head { start(track) } else { end(track) - 1 })
                };
                if kind(track) == "aiVideo" {
                    let (at, length) = (start(track), duration(track));
                    set_range(&mut seq, &ui.track, None, at, length, None)?;
                }
                edit
            }
            Target::Mark(group, key) => {
                let (op, pos) = match *group {
                    "shots" => ("shot.set", "start"), "frames" => ("frame.set", "at"), _ => ("cue.set", "at"),
                };
                let last = duration(track) - 1;
                let marks = list(track, group);
                let Some(index) = marks.iter().position(|m| id(m) == key.as_str()) else { return Err("标记已移除".into()) };
                let new = shift(frame(&marks[index][pos])).min(last);
                if *group != "cues" && marks.iter().any(|m| id(m) != key.as_str() && frame(&m[pos]) == new) {
                    return Err("该帧已有标记".into());
                }
                marks[index][pos] = json!(new);
                marks.sort_by_key(|m| frame(&m[pos]));
                (op, json!({"id":key,(pos):new}), start(track) + new)
            }
        };
        Ok((seq, command(&ui.track, op, args), cursor))
    }
}

#[derive(Clone, Copy)]
enum Zoom { Step(i32), Fit, Frame }

impl VideoState {
    fn pixels_per_second(&self) -> f64 { 48. * 2.0f64.powi(self.zoom) }

    fn time_at(&self, x: Pixels, rate: f64) -> i64 {
        let distance = x.as_f32() as f64 - self.timeline_origin().as_f32() as f64;
        ((distance * rate / self.pixels_per_second()).round() as i64).max(0)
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
        let x = pointer.map(|p| (p - self.timeline.bounds().left()).as_f32() as f64)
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
    fn begin_drag(&mut self, t: &str, target: Target, event: &MouseDownEvent, cx: &mut Context<Self>) {
        if !self.ready() { return; }
        let Some(seq) = self.clip_sequence() else { return };
        let anchor = self.video.time_at(event.position.x, fps(seq));
        let mut cursor = anchor;
        let track = find(&seq["tracks"], t);
        let locked = track.is_some_and(|track| track["locked"] == true || track["linkedTrackId"].is_string());
        let target = if locked { Target::Seek } else { target };
        let snap = self.video.snap && !event.modifiers.alt;
        let scale_key = event.modifiers.control || event.modifiers.platform;
        let points = if snap { snap_points(seq) } else { vec![] };
        let mut edges = Vec::new();
        let mut ids = Vec::new();
        let mut toggle = false;
        if matches!(target, Target::Seek) {
            cursor += snap_shift(&points, anchor, self.video.pixels_per_second() / fps(seq)).unwrap_or(0);
        }
        if let Some(t) = track {
            match &target {
                Target::Mark(group, key) => {
                    if let Some(mark) = find(&t[*group], key) {
                        cursor = start(t) + marker_time(group, mark);
                        edges.push(cursor);
                    }
                }
                Target::Block { clip, edge } => {
                    let block = clip.as_deref().and_then(|key| find(&t["clips"], key)).unwrap_or(t);
                    cursor = cursor.min(end(block) - 1).max(start(block));
                    if let Some(key) = clip {
                        toggle = !event.modifiers.shift && scale_key;
                        ids = self.selected_clip_ids(seq);
                        if toggle {
                            if let Some(i) = ids.iter().position(|k| k == key) { ids.remove(i); }
                            else { ids.push(key.clone()); }
                        } else if *edge != Edge::Body || !ids.contains(key) {
                            ids = vec![key.clone()];
                        }
                    }
                    if !toggle && ids.len() > 1 && *edge == Edge::Body {
                        for (_, c) in clips::members(seq, &ids) { edges.extend([start(c), end(c)]); }
                    } else {
                        if *edge != Edge::Tail { edges.push(start(block)); }
                        if *edge != Edge::Head { edges.push(end(block)); }
                    }
                }
                Target::Seek | Target::Asset(_) => ()
            }
            self.video.track = id(t).to_owned();
            self.form[CLIPS]["ids"] = if event.modifiers.shift || !matches!(target, Target::Block { clip: Some(_), .. }) {
                Value::Null
            } else { json!(ids) };
        }
        if !matches!(target, Target::Asset(_)) { self.video.seek(cursor); }
        if event.modifiers.shift && !t.is_empty() {
            self.cut_at_cursor(None, true, cx);
        } else if !toggle {
            self.video.drag = Some(Drag { target, anchor, delta: 0, snap, scale_key, points, edges, ids, revision: self.data["project"]["revision"].clone() });
        }
        cx.stop_propagation();
        cx.notify();
    }

    // Keep this a local timeline gesture: a global GPUI drag pauses the workbench's input owner.
    pub(super) fn video_asset_source<E: Styled + InteractiveElement>(&self, handle: E, source: &Value, cx: &mut Context<Self>) -> E {
        if !self.ready() { return handle; }
        let asset = AssetDrag::new(source);
        handle.cursor_pointer().on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
            if !this.ready() { return; }
            if let Some(owner) = asset.version_track.as_deref() {
                if this.sequence().is_some_and(|s| rows(&s["tracks"]).iter().any(|t|
                    t["linkedTrackId"] == owner && t["locked"] == true)) { return; }
            } else {
                window.prevent_default();
                this.video.asset = asset.key.clone();
            }
            this.begin_drag("", Target::Asset(asset.clone()), event, cx);
        }))
    }

    fn asset_drop(&self, seq: &Value, position: Point<Pixels>) -> Option<(usize, i64, Placement)> {
        let drag = self.video.drag.as_ref()?;
        let Target::Asset(source) = &drag.target else { return None };
        let lanes = self.video.lanes.as_ref()?;
        if !lanes.clip.contains(&position) { return None; }
        let index = lanes.visible.clone().find(|&i| lanes.grid.bounds(i).contains(&position))?;
        let upper = position.y - lanes.grid.bounds(index).top() < px(28.);
        let track = rows(&seq["tracks"]).get(index)?;
        let asset = find(&self.data["project"]["assets"], &source.key)?;
        let raw = self.video.time_at(position.x, fps(seq));
        let scale = self.video.pixels_per_second() / fps(seq);
        let snapped = raw + snap_shift(&drag.points, raw, scale).unwrap_or(0);
        let (at, action) = placement(track, kind(asset), raw, snapped, upper)?;
        Some((index, at, action))
    }

    fn release_asset(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(drag) = &self.video.drag else { return false };
        let Target::Asset(asset) = &drag.target else { return false };
        let asset = asset.clone();
        let landing = self.sequence().and_then(|seq| {
            let (index, at, action) = self.asset_drop(seq, position)?;
            Some((id(&seq["tracks"][index]).to_owned(), at, action))
        });
        let current = self.ready() && self.data["project"]["revision"] == drag.revision;
        // A release back on the version button still belongs to its normal selection click.
        let allow_click = current && asset.version_track.is_some() && landing.is_none();
        self.video.drag = None;
        if current && let Some((track, at, action)) = landing {
            self.video.track = track;
            self.video.seek(at);
            match action {
                Placement::Clip => {
                    if let Some(edit) = asset.conversion(&self.video.track, at) {
                        self.form[CLIPS]["ids"] = Value::Null;
                        self.timeline_batch(vec![edit], cx);
                    } else { self.place_asset(cx); }
                }
                Placement::Frame | Placement::CutFrame => self.cut_at_cursor(Some(&asset.key), action == Placement::CutFrame, cx),
            }
        }
        cx.notify();
        !allow_click
    }

    fn drag_input(&mut self, input: SliderInput, cx: &mut Context<Self>) -> bool {
        let Some(mut drag) = self.video.drag.take() else { return false };
        if !self.ready() || self.page != CreationPage::Video || self.data["project"]["revision"] != drag.revision {
            return false;
        }
        if matches!(drag.target, Target::Asset(_)) && input != SliderInput::Cancel {
            self.video.drag = Some(drag);
            if matches!(input, SliderInput::Release(_)) { return false; } // release_asset needs both coordinates.
            cx.notify();
            return true;
        }
        let Some(seq) = self.clip_sequence() else { return false };
        let x = match input {
            SliderInput::Preview(x) | SliderInput::Release(x) => x,
            SliderInput::Cancel => { cx.notify(); return true; }
        };
        let position = self.video.time_at(x, fps(seq));
        let scale = self.video.pixels_per_second() / fps(seq);
        drag.delta = position - drag.anchor;
        if matches!(drag.target, Target::Seek) {
            self.video.seek(position + snap_shift(&drag.points, position, scale).unwrap_or(0));
        } else {
            drag.delta += drag.edges.iter().filter_map(|at| snap_shift(&drag.points, at + drag.delta, scale))
                .min_by_key(|d| d.abs()).unwrap_or(0);
            if matches!(input, SliderInput::Release(_)) && drag.delta == 0 && drag.ids.len() > 1
                && let Target::Block { clip: Some(key), .. } = &drag.target {
                // A press inside the group keeps it intact until we know this was just a click.
                self.form[CLIPS]["ids"] = json!([key]);
            } else if matches!(input, SliderInput::Release(_)) && drag.delta != 0 {
                match drag.project(seq, &self.video) {
                    Ok((preview, edit, cursor)) if preview != *seq => {
                        self.video.seek(cursor);
                        self.timeline_batch(vec![edit], cx);
                    }
                    Ok(_) => (),
                    Err(error) => self.error = Some(error),
                }
            }
        }
        if matches!(input, SliderInput::Preview(_)) { self.video.drag = Some(drag); }
        cx.notify();
        true
    }

    fn time_grab(&self, area: Div, key: &str, target: Target, cx: &mut Context<Self>) -> Div {
        let key = key.to_owned();
        area.on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, window, cx| {
            window.prevent_default();
            this.begin_drag(&key, target.clone(), e, cx);
        }))
    }

    fn video_block(&self, track: &Value, clip: Option<&Value>, lane: Lane,
        window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let block = clip.unwrap_or(track);
        let left = x_at(start(block), lane.scale);
        let width = x_at(duration(block), lane.scale).max(2.);
        let height = if ai(track) { 23. } else { LANE - 7. };
        let area_height = if ai(track) { LANE - 3. } else { height };
        if !lane.intersects(left, 3., width, area_height) { return None; }
        let key = id(block);
        let target = |edge| Target::Block { clip: clip.map(|c| id(c).to_owned()), edge };
        let selection = &self.form[CLIPS]["ids"];
        let selected = clip.is_some() && rows(selection).iter().any(|value| value == key);
        let active = selected || (!selection.is_array() && self.video.track == id(track) && contains(block, self.video.cursor));
        let ink = self.palette.colors();
        let color = if active { ink.accent } else if audio(track) { ink.warm } else { ink.text };
        let source = match clip {
            Some(c) => c["assetId"].as_str(),
            None if audio(track) && track["preview"] != true => track["selectedId"].as_str(),
            None => None,
        };
        let asset = source.and_then(|key| find(&self.data["project"]["assets"], key));
        let wave = asset.and_then(|a| self.audio_waveform(track, clip, a, lane.rate, color));
        let title_height = if ai(track) && wave.is_some() { 15. } else { 20. };
        let title_left = left.max(lane.clip.left().as_f32());
        let title_width = (left + width).min(lane.clip.right().as_f32()) - title_left;
        let name = asset.map_or_else(|| track_name(kind(track)), |a| label(&a["name"]));
        let link = if track["linkedTrackId"].is_string() { "AI 原声 · " } else if block["link"].is_string() { "联 · " } else { "" };
        let timing = format!("{:.3} s · {} 帧", duration(block) as f64 / lane.rate, duration(block));
        let two_lines = !ai(track) && wave.is_none();
        let mut title = format!("{link}{name}");
        if !two_lines { title.push_str(&format!(" · {timing}")); }
        let text = |size| div().ml(px(title_left - left)).w(px(title_width)).truncate().px(px(12.))
            .text_size(px(size)).line_height(px(title_height));
        let face = ElementId::from(format!("video-block-{}-{key}", id(track)));
        let enabled = self.ready() && track["locked"] != true && !track["linkedTrackId"].is_string();
        let body = self.time_grab(div().w_full().h(px(height)).flex().flex_col().justify_center().overflow_hidden(),
            id(track), target(Edge::Body), cx).id(face.clone()).cursor_pointer().rounded(px(7.))
            .when(self.palette == NativePalette::Contrast, |d| d.border_1().border_color(rgb(color)))
            .when(active, |d| d.child(div().absolute().top_0().left_0().w_full().h(px(2.)).bg(rgb(color))))
            .child(text(14.).text_color(rgb(color)).when(selected, |d| d.child("✓ ")).child(title))
            .when(two_lines, |d| d.child(text(13.).text_color(rgb(ink.muted)).child(timing)))
            .children(wave);
        let mut element = div().absolute().left(px(left)).top(px(3.)).w(px(width)).h(px(area_height))
            .child(style::selection_feedback(body, face, self.wire.scope().epoch, enabled, 7., self.palette, window, cx));
        // Keep both grips above the opening cut and any marks close to the edges.
        if ai(track) { element = self.video_marks(element, track, lane, window, cx); }
        if !enabled { return Some(element); }
        for (edge, side) in [(Edge::Head, "head"), (Edge::Tail, "tail")] {
            let grip_id = ElementId::from(format!("video-{side}-{}-{key}", id(track)));
            let grip = self.time_grab(div().absolute().top_0().h(px(height)).w(px((width * 0.25).min(12.)))
                .map(|d| if edge == Edge::Head { d.left_0() } else { d.right_0() })
                .flex().items_center().justify_center(), id(track), target(edge), cx)
                .id(grip_id.clone()).cursor(gpui::CursorStyle::ResizeLeftRight);
            let (grip, gain) = style::feedback(grip, grip_id, self.wire.scope().epoch, enabled, self.palette, window, cx);
            element = element.child(grip.child(div().w(px(3.)).h(gpui::relative(0.68)).rounded_full()
                .bg(rgb(color).opacity(if self.palette == NativePalette::Contrast { 1. } else { 0.62 + 0.38 * gain }))));
        }
        Some(element)
    }

    fn video_marks(&self, mut lane: Div, t: &Value, view: Lane, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let scale = view.scale;
        for group in ["shots", "frames", "cues"] {
            let marks = rows(&t[group]);
            let cut = group == "shots";
            let pos = if cut { "start" } else { "at" };
            let (top, height, max_width) = if cut { (3., 23., 8.) } else { (28., 34., 55.) };
            let x = |m: &Value| x_at(start(t) + frame(&m[pos]), scale);
            let first = marks.partition_point(|m| x(m) + max_width <= view.clip.left().as_f32());
            for (i, mark) in marks.iter().enumerate().skip(first) {
                let at = frame(&mark[pos]);
                let left = x(mark);
                if at >= duration(t) || left >= view.clip.right().as_f32() { break; }
                let next = marks.get(i + 1).map_or(duration(t), |m| frame(&m[pos])).min(duration(t));
                let width = x_at(next - at, scale).clamp(2., max_width);
                if !view.intersects(left, top, width, height) { continue; }
                let lock = t["locked"] == true || (cut && at == 0);
                let target = if lock { Target::Seek } else { Target::Mark(group, id(mark).to_owned()) };
                let element_id = ElementId::from(format!("video-mark-{}", id(mark)));
                let base = div().absolute().left(px(x_at(at, scale))).top(px(top - 3.)).h(px(height)).w(px(width)).overflow_hidden();
                let base = self.time_grab(base, id(t), target, cx).id(element_id.clone())
                    .cursor(if lock { gpui::CursorStyle::Crosshair } else { gpui::CursorStyle::ResizeLeftRight });
                let (base, gain) = style::feedback(base, element_id, self.wire.scope().epoch, self.ready(), p, window, cx);
                let ink = rgb(if cut { p.colors().accent } else { p.colors().text });
                let mut mark_area = base.flex().items_center().gap_1().text_size(px(13.))
                    .child(div().h_full().flex_none().w(px(if cut { 3. } else { 1. }))
                        .bg(ink.opacity(if p == NativePalette::Contrast { 1. } else { 0.66 + 0.34 * gain })));
                if group == "frames" {
                    if let Some(asset) = find(&self.data["project"]["assets"], label(&mark["assetId"])) {
                        mark_area = mark_area.child(self.thumb(label(&asset["thumbnail"]), 47., 32.)
                            .when(mark["submit"] == false, |d| d.opacity(0.5)));
                    }
                } else if group == "cues" {
                    mark_area = mark_area.child(div().truncate().child(format!("♪ {}", label(&mark["text"]))));
                }
                lane = lane.child(mark_area);
            }
        }
        lane
    }

    fn timeline_zoom(&mut self, step: Zoom, at: Option<Pixels>) {
        let Some(seq) = self.sequence() else { return };
        let (length, rate) = (extent(seq), fps(seq));
        self.video.zoom_at(step, at, length, rate);
    }

    pub(super) fn timeline_seek(&mut self, frame: i64) {
        let Some(rate) = self.sequence().map(fps) else { return };
        self.video.seek(frame);
        self.video.reveal_cursor(rate);
    }

    fn timeline_wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready() || self.video.drag.is_some() { return; }
        let d = event.delta.pixel_delta(window.line_height());
        if event.modifiers.control && d.y != px(0.) {
            self.timeline_zoom(Zoom::Step(if d.y > px(0.) { 1 } else { -1 }), Some(event.position.x));
        } else if event.modifiers.shift {
            self.video.pan((self.video.timeline.offset().x + d.x + d.y).as_f32());
        } else { return; }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    fn video_track_name(&self, track: &Value, number: usize, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let key = id(track).to_owned();
        let active = self.video.track == key;
        let at = start(track);
        let ink = self.palette.colors();
        let color = if active { ink.accent } else if audio(track) { ink.warm } else { ink.text };
        let code = format!("{}{number}", if audio(track) { "A" } else { "V" });
        let name = track["name"].as_str().unwrap_or_else(|| track_name(kind(track)));
        let mut detail = [("locked", "锁定"), ("hidden", "隐藏"), ("muted", "静音"), ("solo", "独奏")]
            .into_iter().filter_map(|(flag, title)| (track[flag] == true).then_some(title)).collect::<Vec<_>>().join(" · ");
        if detail.is_empty() {
            detail = match kind(track) {
                "aiVideo" => format!("{} 镜", rows(&track["shots"]).len()),
                "aiAudio" => format!("{} 个提示点", rows(&track["cues"]).len()),
                _ => format!("{} 段", rows(&track["clips"]).len()),
            };
        }
        let title: gpui::SharedString = format!("{code} · {name} · {detail}").into();
        let contrast = self.palette == NativePalette::Contrast;
        let button = self.action(format!("video-track-{key}"), "", window, cx, move |this, _| {
            this.video.track = key.clone();
            this.timeline_seek(at);
        }).w_full().h(px(52.)).min_w_0().overflow_hidden().px_2().gap_2().selected(active)
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .accessibility_label(title.clone())
            .tooltip(move |_, cx| cx.new(|_| crate::controls::StatusHint(title.clone(), contrast)).into())
            .child(style::CodeText(div().flex_none().text_size(px(15.)).text_color(rgb(color))
                .font_weight(gpui::FontWeight::SEMIBOLD).when(active, |d| d.underline()).child(code)))
            .child(div().flex_1().min_w_0().text_left().line_height(px(19.))
                .child(div().text_size(px(15.)).truncate().text_color(rgb(if active { color } else { ink.text })).child(name.to_owned()))
                .child(div().text_size(px(13.)).truncate().text_color(rgb(ink.muted)).child(detail)));
        div().size_full().min_w_0().flex().items_center().child(button)
    }

    fn video_lane(&self, track: &Value, view: Lane, landing: Option<(i64, Placement)>,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let colors = self.palette.colors();
        let mut lane = self.time_grab(div().relative().size_full().cursor(gpui::CursorStyle::Crosshair)
            .child(div().absolute().bottom_0().w_full().h(px(1.)).bg(rgb(colors.border))), id(track), Target::Seek, cx);
        if ai(track) {
            lane = lane.children(self.video_block(track, None, view, window, cx));
        } else {
            // Starts are sorted. An earlier, long clip can still cross the left edge.
            let clips = rows(&track["clips"]);
            let stop = clips.partition_point(|c| x_at(start(c), view.scale) < view.clip.right().as_f32());
            lane = lane.children(clips[..stop].iter().filter_map(|c| self.video_block(track, Some(c), view, window, cx)));
        }
        if let Some((at, action)) = landing {
            let title = match action { Placement::Clip => "插入片段", Placement::Frame => "放入本镜头", Placement::CutFrame => "切镜放图" };
            lane = lane.child(div().absolute().left(px(x_at(at, view.scale))).h_full().px_1()
                .border_l_2().border_color(rgb(colors.accent)).text_size(px(14.)).child(format!("{title} · 第 {at} 帧")));
        }
        lane
    }

    fn video_lanes(&self, seq: Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let count = rows(&seq["tracks"]).len();
        let rate = fps(&seq);
        let pps = self.video.pixels_per_second();
        let scale = pps / rate;
        let rate_label = if frame(&seq["fpsDen"]) > 1 { format!("{}/{} fps", seq["fps"], seq["fpsDen"]) }
            else { format!("{rate} fps") };
        let length = extent(&seq);
        let width = self.video.width(length, rate);
        let ruler = self.video_ruler(&seq, length, scale, cx);
        let mut counts = [0; 2];
        let mut active = None;
        let numbers: Vec<_> = rows(&seq["tracks"]).iter().enumerate().map(|(i, t)| {
            if id(t) == self.video.track { active = Some(i); }
            let n = &mut counts[audio(t) as usize];
            *n += 1;
            *n
        }).collect();
        let seq = Rc::new(seq);
        let labels = seq.clone();
        let owner = cx.weak_entity();
        let gutter = || div().flex().flex_col().w(px(146.)).max_w(gpui::relative(0.35)).min_w_0().flex_none();
        let names = gutter()
            .child(RowBand::new(count, LANE, 0., move |visible, _, window, cx| {
                owner.update(cx, |view, cx| visible.map(|i| view.video_track_name(&labels["tracks"][i], numbers[i], window, cx)
                    .into_any_element()).collect()).unwrap_or_default()
            }));
        let owner = cx.weak_entity();
        let tracks = RowBand::new(count, LANE, 0., move |visible, grid, window, cx| {
            let clip = window.content_mask().bounds;
            owner.update(cx, |view, cx| {
                // Reveal a newly selected off-screen track once, then let manual scrolling win.
                let desk = &mut view.video.desk;
                if desk.active_row != active {
                    desk.active_row = active;
                    if let Some(i) = active && !visible.contains(&i) && !visible.is_empty() {
                        let delta = desk.tracks.bounds().center().y - grid.bounds(i).center().y;
                        desk.tracks.set_offset(desk.tracks.offset() + point(px(0.), delta));
                        window.request_animation_frame();
                    }
                }
                view.video.lanes = Some(LaneViewport { visible: visible.clone(), grid, clip });
                let landing = view.asset_drop(&seq, window.mouse_position());
                visible.map(|i| {
                    let clip = Bounds::new(clip.origin - grid.bounds(i).origin, clip.size);
                    let lane = Lane { clip, rate, scale };
                    let drop = landing.filter(|&(row, _, _)| row == i).map(|(_, at, action)| (at, action));
                    view.video_lane(&seq["tracks"][i], lane, drop, window, cx).into_any_element()
                }).collect()
            }).unwrap_or_default()
        });
        let lanes = div().relative().w(px(width)).min_w(gpui::relative(1.)).min_h(gpui::relative(1.))
            .flex_none().flex().flex_col().child(tracks)
            .on_scroll(cx.listener(Self::timeline_wheel));
        let needle = div().absolute().left(px(x_at(self.video.cursor, scale))).top_0().bottom_0()
            .w(px(2.)).bg(rgb(p.colors().accent));
        let focus = window.use_keyed_state("video-timeline-keys", cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
        let key_focus = focus.clone();
        let lines = div().id("video-scroll-x").min_w_0().flex_1().overflow_x_scroll()
            .restrict_scroll_to_axis().track_scroll(&self.video.timeline)
            .child(lanes.child(needle));
        let tracks = div().id("video-scroll-y").w_full().flex_1().min_h_0().flex().flex_col()
            .overflow_y_scroll().restrict_scroll_to_axis().track_scroll(&self.video.desk.tracks)
            .on_scroll(cx.listener(|this, e: &ScrollEvent, window, cx| {
                if this.video.desk.tracks.max_offset().y > px(0.) || e.delta.pixel_delta(window.line_height()).x != px(0.) {
                    cx.stop_propagation();
                }
            }))
            .child(div().w_full().min_h(gpui::relative(1.)).flex_shrink_0().flex().gap_2().child(names).child(lines));
        // Prepaint the lanes first. The fixed ruler reads this frame's snapped
        // horizontal origin after GPUI has clamped the scroll range.
        let fixed = div().absolute().top_0().left_0().h(px(RULER)).w_full().flex().gap_2()
            .child(gutter().justify_center().truncate().text_size(px(14.)).child(rate_label))
            .child(div().flex_1().min_w_0().overflow_hidden().child(ruler));
        let surface = div().id("video-timeline-surface").relative().size_full().flex().flex_col().pt(px(RULER))
            .role(gpui::Role::Group).aria_label(shortcuts::FINE_HINT)
            .track_focus(&focus).focus_visible(move |d| d.border_1().border_color(rgb(p.colors().accent)))
            .capture_any_mouse_down(move |e, window, cx| {
                if e.button == MouseButton::Left { window.focus(&focus, cx); }
            })
            .on_key_down(cx.listener(move |this, event, window, cx| {
                if key_focus.is_focused(window) { this.timeline_key(event, window, cx); }
            })).child(tracks).child(fixed);
        div().w_full().min_w_0().h(px(128.)).flex_grow(1.).flex_shrink_0().child(surface)
    }

    pub(super) fn video_gestures(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let weak = cx.weak_entity();
        canvas(|_, _, _| (), move |_, _, window, _| {
            let asset = weak.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left
                    && asset.update(cx, |view, cx| view.release_asset(event.position, cx)).unwrap_or(false) {
                    cx.stop_propagation();
                }
            });
            capture_slider(window, move |input, cx| {
                weak.update(cx, |view, cx| {
                    if view.video.desk.resize(input) || view.scrub_program(input) {
                        cx.notify();
                        true
                    } else { view.drag_input(input, cx) }
                }).unwrap_or(false)
            });
        }).absolute().inset_0()
    }

    fn track_choices(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut add = style::actions().gap_1();
        for k in ["video", "image", "audio", "aiVideo"] {
            add = add.child(self.action(format!("video-add-{k}"), &format!("＋ {}", track_name(k)), window, cx,
                move |this, cx| this.add_track(k, cx)).px_2().text_size(px(15.)));
        }
        for &(mode, name) in inspector::AUDIO_MODES {
            add = add.child(self.action(format!("video-add-{mode}"), &format!("＋ AI {name}"), window, cx,
                move |this, cx| this.add_track(mode, cx)).px_2().text_size(px(15.)));
        }
        add
    }

    pub(super) fn video_timeline(&mut self, seq: Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let empty = rows(&seq["tracks"]).is_empty();
        let current = self.video.desk.timeline;
        let mut edit = style::actions().gap_1().child(studio::heading("时间线").mr_2());
        for (tool, title) in [(Controls::Tracks, "＋ 轨道"), (Controls::Seek, "时间码定位"),
            (Controls::Drag, "拖动选项"), (Controls::Help, "快捷键")] {
            if tool == Controls::Tracks && empty { continue; }
            let open = current == Some(tool);
            let button = self.action(("timeline-tools", tool as usize), title, window, cx, move |this, _| {
                this.video.desk.timeline = (!open).then_some(tool);
            }).px_2().on_any_mouse_down(|_, window, _| window.prevent_default());
            edit = edit.child(studio::active(button, open, p));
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
        let mut panel = pane(p, cx).flex_grow(1.).flex_shrink_0()
            .child(style::actions().justify_between().child(edit).child(tools));
        if empty || current == Some(Controls::Tracks) {
            panel = panel.child(self.track_choices(window, cx));
        }
        match current {
            Some(Controls::Seek) => panel = panel.child(self.timecode_controls(&seq, window, cx)),
            Some(Controls::Drag) => {
                panel = panel.child(style::actions()
                    .child(self.action("video-scale", if self.video.scale { "AI 时长 · 等比缩放" } else { "AI 时长 · 保留时点" }, window, cx,
                        |this, _| this.video.scale = !this.video.scale).selected(self.video.scale))
                    .child(self.action("video-snap", if self.video.snap { "✓ 吸附切点 · AI 时长" } else { "逐帧拖动" }, window, cx,
                        |this, _| this.video.snap = !this.video.snap).selected(self.video.snap)));
            }
            Some(Controls::Help) => {
                panel = panel.child(studio::caption("Ctrl+单击加选或取消，拖动所选片段一起移动。Ctrl+C 复制，Ctrl+V 按原轨粘贴，Delete 删除。点轨名选择目标轨，点标尺定位。", p))
                    .child(studio::caption("← → 逐帧，Shift+← → 跳约 1 秒，↑ ↓ 跳切点或标记，空格播放／暂停，I / O 设入点／出点，S 或 Shift+单击切分／切镜。Ctrl+滚轮缩放，Shift+滚轮平移。拖 AI 轨两端调整时长，按住 Ctrl 等比缩放，Alt 暂停吸附。", p))
                    .child(self.fine_hint(&seq));
            }
            _ => {}
        }
        if let Some(asset) = find(&self.data["project"]["assets"], &self.video.asset) {
            let key = ElementId::from(format!("video-drag-{}", id(asset)));
            let title = match kind(asset) {
                "image" => "拖至图像轨或 AI 视频：上栏切镜放图，下栏仅放图",
                "audio" => "拖至音频轨", _ => "拖至视频轨",
            };
            let cover = label(&asset["thumbnail"]);
            let handle = div().id(key.clone()).flex().flex_wrap().items_center().gap_1().px_2().min_h(px(40.))
                .min_w_0().max_w_full().rounded(px(10.)).text_size(px(14.)).line_height(px(20.))
                .when(!cover.is_empty(), |d| d.child(self.thumb(cover, 44., 34.)))
                .child(div().max_w(px(140.)).truncate().child(label(&asset["name"]).to_owned())).child(title);
            let handle = self.video_asset_source(handle, asset, cx);
            panel = panel.child(style::actions().child(style::selection_feedback(handle, key,
                self.wire.scope().epoch, self.ready(), 10., p, window, cx).with_images()));
        }
        // Selection changes on pointer-down. Keep the grabbed lane under the pointer.
        let selection = self.clip_actions(&seq, window, cx);
        panel.child(self.video_lanes(seq, window, cx)).child(selection)
    }
}

#[cfg(test)]
#[test]
fn version_drag_carries_the_source_cut_even_after_activating_the_drop_lane() {
    for kind in ["aiAudio", "aiVideo"] {
        let drag = AssetDrag::new(&json!({"kind":kind, "id":"source", "selectedId":"take"}));
        assert_eq!(drag.conversion("lane", 73), Some(json!({"op":"version.convert", "args":{
            "trackId":"source", "assetId":"take", "targetTrackId":"lane", "start":73}})));
    }
    assert!(AssetDrag::new(&json!({"kind":"video", "id":"take"})).conversion("lane", 73).is_none());
}

#[cfg(test)]
#[test]
fn asset_landing_respects_media_kind_locks_and_local_ai_targets() {
    for kind in ["image", "audio", "video"] {
        let mut track = json!({"kind":kind,"start":100,"duration":20});
        assert_eq!(placement(&track, kind, 32, 30, false), Some((30, Placement::Clip)));
        track["locked"] = json!(true);
        assert_eq!(placement(&track, kind, 32, 30, false), None);
    }
    assert_eq!(placement(&json!({"kind":"audio"}), "video", 1, 1, false), None);
    assert_eq!(placement(&json!({"kind":"audio","linkedTrackId":"v"}), "audio", 1, 1, false), None);
    let track = json!({"kind":"aiVideo","start":100,"duration":20});
    assert_eq!(placement(&track, "video", 100, 100, true), None);
    assert_eq!(placement(&track, "image", 103, 100, true), Some((100, Placement::CutFrame)));
    assert_eq!(placement(&track, "image", 119, 120, false), Some((119, Placement::Frame)));
    assert_eq!(placement(&track, "image", 120, 120, false), None);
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

#[cfg(test)]
#[test]
fn lane_clip_keeps_crossing_blocks_and_skips_invisible_marker_rows() {
    let clip = Bounds::new(point(px(400.), px(28.)), gpui::size(px(200.), px(20.)));
    let lane = Lane { clip, rate: 30., scale: 1. };
    assert!(lane.intersects(0., 3., 800., 57.));
    assert!(lane.intersects(599., 28., 2., 34.));
    assert!(!lane.intersects(0., 28., 400., 34.));
    assert!(!lane.intersects(600., 28., 2., 34.));
    assert!(!lane.intersects(430., 3., 8., 23.));
}

#[cfg(test)]
fn edge_drag(clip: Option<&str>, edge: Edge, delta: i64) -> Drag {
    Drag { target: Target::Block { clip: clip.map(str::to_owned), edge }, anchor: 0, delta,
        snap: true, scale_key: false, points: vec![], edges: vec![], ids: vec![], revision: json!(1) }
}

#[cfg(test)]
#[test]
fn ai_head_fixes_the_end_and_restores_marks_and_the_edited_opening() {
    let seq = json!({"fps":30000,"fpsDen":1001,"tracks":[
        {"id":"v","kind":"aiVideo","start":90,"duration":450,"selectedId":"film",
         "model":"m","modelSpec":{"model":"m","durations":[5,10,15]},
         "shots":[{"id":"a","start":0},{"id":"b","start":120},{"id":"c","start":300}],
         "frames":[{"at":60},{"at":150}]},
        {"kind":"audio","id":"s","start":90,"duration":450,"clips":[{"link":"v","start":90,"duration":450,"offset":0}]}
    ]});
    let ui = VideoState { track: "v".into(), ..Default::default() };
    let (mut preview, edit, cursor) = edge_drag(None, Edge::Head, 130).project(&seq, &ui).unwrap();
    assert_eq!(edit, command("v", "track.resize", json!({"head":true,"duration":320,"snap":true,"scale":false})));
    assert_eq!(cursor, 240);
    for t in rows(&preview["tracks"]) { assert_eq!((start(t), end(t)), (240, 540)); }
    let v = &mut preview["tracks"][0];
    assert_eq!(v["headTrim"], json!({"opening":-30,"shots":[{"id":"a","start":-150}],"frames":[{"at":-90}]}));
    assert_eq!(v["frames"], json!([{"at":0}]));
    v["shots"][0]["prompt"] = json!("接续");
    let (restored, _, _) = edge_drag(None, Edge::Head, -150).project(&preview, &ui).unwrap();
    let mut expected = seq;
    expected["tracks"][0]["shots"][1]["prompt"] = json!("接续");
    assert_eq!(restored, expected);
}

#[cfg(test)]
#[test]
fn ai_scale_applies_to_both_edges_and_hidden_cues() {
    let mut track = json!({"id":"a","kind":"aiAudio","mode":"tts","start":20,"duration":120,
        "cues":[{"at":5,"duration":8},{"at":40,"duration":20}]});
    resize_track(&mut track, 100, false, true).unwrap();
    let seq = json!({"fps":24,"fpsDen":1,"tracks":[track]});
    for (edge, delta, at) in [(Edge::Head,50,90), (Edge::Tail,-50,40)] {
        let mut drag = edge_drag(None, edge, delta);
        drag.scale_key = edge == Edge::Head;
        let ui = VideoState { track: "a".into(), scale: edge == Edge::Tail, ..Default::default() };
        let (mut preview, edit, _) = drag.project(&seq, &ui).unwrap();
        assert_eq!(edit["args"]["scale"], true);
        let t = &mut preview["tracks"][0];
        assert_eq!((start(t), duration(t)), (at, 50));
        assert_eq!(t["headTrim"]["cues"], json!([{"at":-7,"duration":4}]));
        resize_track(t, 60, false, true).unwrap();
        assert_eq!(t["cues"], json!([{"at":3,"duration":4},{"at":20,"duration":10}]));
        assert!(t.get("headTrim").is_none());
    }
}

#[cfg(test)]
#[test]
fn duration_steps_use_seconds_and_only_the_selected_model() {
    let seq = json!({"fps":30000,"fpsDen":1001});
    let mut track = json!({"model":"m","modelSpec":{"model":"m","durations":[30,60]}});
    assert_eq!(snap_track_duration(&seq, &track, 1349), 1798);
    for mode in ["tts", "sfx"] {
        track["mode"] = json!(mode);
        assert_eq!(snap_track_duration(&seq, &track, 1349), 1349);
    }
    for t in [json!({"model":"m"}), json!({"model":"m","modelSpec":{"model":"old","durations":[5]}})] {
        assert_eq!(snap_track_duration(&seq, &t, 1349), 1349);
    }
}

#[cfg(test)]
#[test]
fn source_phase_and_retimed_cuts_stay_with_the_timeline_service() {
    let ui = VideoState { track: "v".into(), ..Default::default() };
    for mut c in [json!({"offset":2.5}), json!({"offset":2,"speed":-1}),
        json!({"offset":2,"speedKeys":[{"at":3,"speed":0.5}]})] {
        c["id"] = json!("c"); c["start"] = json!(10); c["duration"] = json!(20);
        let seq = json!({"tracks":[{"kind":"video","id":"v","clips":[c]}]});
        for edge in [Edge::Head, Edge::Tail] {
            let (preview, edit, _) = edge_drag(Some("c"), edge, 4).project(&seq, &ui).unwrap();
            assert!(edit["args"].get("offset").is_none());
            if c["offset"] == 2.5 && edge == Edge::Head { assert_eq!(preview["tracks"][0]["clips"][0]["offset"], 6.5); }
        }
    }
}

#[cfg(test)]
#[test]
fn drag_preview_and_command_share_trim_points_on_all_streams() {
    let seq = json!({"fps":24,"fpsDen":1,"tracks":[
        {"id":"video","kind":"video","clips":[{"id":"c","link":"l","start":20,"duration":120,"offset":10}]},
        {"id":"sound","kind":"audio","clips":[{"id":"a","link":"l","start":20,"duration":120,"offset":10}]}
    ]});
    let ui = VideoState { track: "sound".into(), ..Default::default() };
    let drag = Drag { points: snap_points(&seq), ..edge_drag(Some("a"), Edge::Head, 8) };
    assert_eq!(snap_shift(&drag.points, 137, 2.), Some(3));
    assert_eq!(snap_shift(&drag.points, 137, 4.), None);
    let (preview, edit, cursor) = drag.project(&seq, &ui).unwrap();
    assert_eq!(cursor, 28);
    assert_eq!(edit, json!({"op":"clip.trim","args":{"trackId":"sound","id":"a","start":28,"duration":112,"offset":18}}));
    for t in rows(&preview["tracks"]) {
        let c = &t["clips"][0];
        assert_eq!((start(c), end(c), frame(&c["offset"])), (28, 140, 18));
    }
}
